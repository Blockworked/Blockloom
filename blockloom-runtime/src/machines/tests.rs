//! Machines in whole headless worlds: real joints, bodies and characters.

use super::trial::play;
use super::*;
use blockloom_core::machine::kits;
use blockloom_core::machine::make::{Brief, Lock, offers, take};
use blockloom_core::machine::spec::*;
use blockloom_core::physics::spec::ColliderSpec;
use blockloom_core::project::{Project, Scene};
use blockloom_core::scene::Visual;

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
    scene
        .add_collider(&id, ColliderSpec::from_look(), &library)
        .unwrap();
}

/// A hall, a wall with an opening, a yard, a gap, and a ledge after it.
fn grounds() -> Project {
    blockloom_core::init();
    let mut project = Project::starter("Machines", Mode::ThreeD);
    let scene = project.active_scene_mut();
    scene.actors.clear();
    slab(scene, "Floor", [-10.0, -1.0, -10.0], [10.0, 0.0, 14.0]);
    slab(scene, "Left wall", [-10.0, 0.0, -0.15], [-1.0, 3.2, 0.15]);
    slab(scene, "Right wall", [1.0, 0.0, -0.15], [10.0, 3.2, 0.15]);
    slab(scene, "Lintel", [-1.0, 2.5, -0.15], [1.0, 3.2, 0.15]);
    slab(scene, "Far floor", [-10.0, -1.0, 21.0], [10.0, 0.0, 34.0]);
    slab(scene, "Ledge", [-10.0, 0.0, 34.0], [10.0, 3.0, 44.0]);
    for (name, at) in [
        ("Hall", [0.0, 0.0, -5.0]),
        ("Yard", [0.0, 0.0, 6.0]),
        ("Shore", [0.0, 0.0, 26.0]),
        ("Top", [0.0, 3.0, 38.0]),
    ] {
        scene.add_actor(kits::place_marker(name, at.into(), ""));
    }
    project.physics.stamp();
    project
}

/// Puts the best machine for `places` in the grounds and walks through it.
fn walk_through(places: &[&str], locks: &[Lock], seed: u64) {
    let mut project = grounds();
    let brief = Brief {
        places: places.iter().map(|p| p.to_string()).collect(),
        locks: locks.to_vec(),
        seed,
        ..Brief::default()
    };
    let settings = project.physics.clone();
    let found = offers(project.active_scene(), &settings, &brief).unwrap();
    for offer in found {
        let mut project = project.clone();
        let root = take(project.active_scene_mut(), &offer).unwrap();
        let trial = play(&project, None, &root, &offer.verdict.steps).unwrap();
        assert!(
            trial.through,
            "{}: {}\n{:#?}\n{:#?}",
            offer.about, trial.why, trial.steps, trial.events
        );
        assert_eq!(trial.broken, 0);
    }
    project.name.clear();
}

#[test]
fn a_body_gets_through_doors_and_gates() {
    walk_through(&["Hall", "Yard"], &[Lock::Lever, Lock::Timer], 1);
}

#[test]
fn a_crate_on_a_plate_holds_a_door() {
    walk_through(&["Hall", "Yard"], &[Lock::Crate], 1);
}

#[test]
fn a_body_gets_over_a_gap() {
    walk_through(&["Yard", "Shore"], &[Lock::Lever, Lock::Order], 1);
}

#[test]
fn a_body_gets_up_a_ledge() {
    walk_through(&["Shore", "Top"], &[Lock::Lever, Lock::Charge], 1);
}

#[test]
fn a_body_gets_all_the_way() {
    walk_through(&["Hall", "Yard", "Shore", "Top"], &[], 3);
}

/// Many machines nobody picked, each walked through by a body.
#[test]
#[ignore = "takes a while: run it by hand after changing kits or making"]
fn whatever_it_offers_works_for_a_body() {
    for seed in 10..22 {
        walk_through(&["Hall", "Yard", "Shore", "Top"], &[], seed);
    }
}

// ─── Going wrong ────────────────────────────────────────────────────────────

/// A running game with one machine in it, and someone to work it.
struct Stage {
    app: App,
    root: String,
}

impl Stage {
    fn of(project: Project, root: &str) -> Self {
        blockloom_core::value::register_blockloom_operators();
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.vm.load(&project);
        engine.project = project;
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
        app.update();
        let mut stage = Self {
            app,
            root: root.to_string(),
        };
        stage.wait(0.6);
        stage
    }

    fn wait(&mut self, seconds: f32) {
        for _ in 0..(seconds * 60.0) as u32 {
            self.app.update();
        }
    }

    fn engine(&mut self) -> Mut<'_, Engine> {
        self.app.world_mut().non_send_mut::<Engine>()
    }

    fn id(&mut self, name: &str) -> String {
        let engine = self.engine();
        let ids: Vec<String> = engine.entities.keys().cloned().collect();
        let named = |id: &String| engine.actor(id).is_some_and(|a| a.name == name);
        ids.into_iter()
            .find(named)
            .unwrap_or_else(|| panic!("no {name}"))
    }

    /// Puts it there the way a block does.
    fn put(&mut self, name: &str, at: [f32; 3]) {
        let actor = self.id(name);
        let mut effects = self.app.world_mut().resource_mut::<PendingEffects>();
        effects.0.push(Effect::GoTo {
            actor,
            position: at,
        });
        self.app.update();
    }

    fn at(&mut self, name: &str) -> Vec3 {
        let id = self.id(name);
        let entity = self.engine().entities[&id];
        self.app
            .world()
            .get::<Transform>(entity)
            .unwrap()
            .translation
    }

    fn word(&mut self, part: &str) -> String {
        let machines = self.app.world().resource::<Machines>();
        let (plan, run) = machines.run(&self.root).expect("it runs");
        run.word(plan, plan.part(part).unwrap())
    }

    fn why(&mut self, part: &str) -> String {
        let machines = self.app.world().resource::<Machines>();
        let (plan, run) = machines.run(&self.root).expect("it runs");
        run.why(plan.part(part).unwrap()).to_string()
    }

    /// Runs a verb the way a block of `by` does.
    fn verb(&mut self, by: &str, verb: &str, args: Vec<serde_json::Value>) {
        let actor = self.id(by);
        let mut effects = self.app.world_mut().resource_mut::<PendingEffects>();
        effects.0.push(Effect::Verb {
            actor,
            verb: verb.into(),
            args,
        });
        self.app.update();
    }

    fn work(&mut self, by: &str, part: &str) {
        let root = self.root.clone();
        self.verb(by, "work_control", vec![part.into(), root.into()]);
    }

    /// Asks with a number and answers what became of it.
    fn ask(&mut self, by: &str, what: &str, part: &str, stop: &str, n: u64, wiring: u64) -> String {
        let root = self.root.clone();
        let args = vec![
            root.clone().into(),
            what.into(),
            part.into(),
            stop.into(),
            n.into(),
            wiring.into(),
        ];
        self.verb(by, "ask_machine", args);
        let me = self.id(by);
        let view = sense::read(|s| s.machines.views[&root].clone());
        let mine = view
            .answers
            .into_iter()
            .find(|(who, m, _)| *who == me && *m == n);
        mine.expect("an answer").2
    }

    fn events(&mut self) -> Vec<Happened> {
        let machines = self.app.world().resource::<Machines>();
        machines.log.iter().map(|(_, e)| e.clone()).collect()
    }
}

/// Someone with a body, standing there.
fn person(name: &str, at: [f32; 3]) -> Actor {
    use blockloom_core::physics::controller::CharacterControllerSpec;
    use blockloom_core::physics::motor::{CharacterMotorSpec, MotorOwner};
    let mut actor = Actor::blank(name, Mode::ThreeD);
    let controller = CharacterControllerSpec::for_mode(Mode::ThreeD);
    let up = controller.height / 2.0 + controller.skin_width + 0.01;
    actor.components.placement_mut().position = [at[0], at[1] + up, at[2]];
    actor
        .components
        .insert(ActorComponent::CharacterController { controller });
    actor.components.insert(ActorComponent::CharacterMotor {
        motor: CharacterMotorSpec {
            owner: MotorOwner::Ai,
            ..CharacterMotorSpec::for_mode(Mode::ThreeD)
        },
    });
    actor
}

/// A lever at the opening that slides a gate over `run` metres, with Ann in
/// reach of it and Bob across the hall.
fn gated(edit: impl FnOnce(&mut Scene, &mut MachineSpec)) -> (Project, String) {
    use kits::{Kit, Spot};
    let mut project = grounds();
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    let root = scene.add_actor(kits::root("Way", [0.0; 3].into(), MachineSpec::default()));
    let mut machine = MachineSpec::default();
    let gate = Kit::Gate {
        wide: 2.2,
        high: 2.4,
        run: 2.2,
    };
    let mut add = |scene: &mut Scene, kit, label: &str, at: [f32; 3]| {
        let spot = Spot { at, turn: 0.0 };
        let made = kits::add(scene, &library, &root, kit, label, spot).unwrap();
        kits::join(&mut machine, label, &made).unwrap()
    };
    let lever = add(scene, Kit::Lever, "Lever", [2.0, 0.0, -2.0]);
    let gate = add(scene, gate, "Gate", [0.0, 0.0, -0.3]);
    machine.wire((&lever, "on"), (&gate, "drive"));
    scene.add_actor(person("Ann", [2.0, 0.0, -3.0]));
    scene.add_actor(person("Bob", [-7.0, 0.0, -7.0]));
    edit(scene, &mut machine);
    *scene
        .actor_mut(&root)
        .unwrap()
        .components
        .machine_mut()
        .unwrap() = machine;
    (project, root)
}

#[test]
fn a_gate_that_is_blocked_goes_back_and_never_says_it_is_open() {
    let (project, root) = gated(|scene, _| {
        slab(scene, "Pillar", [1.6, 0.0, -0.6], [2.0, 2.0, -0.2]);
    });
    let mut stage = Stage::of(project, &root);
    assert_eq!(stage.word("gate"), "closed");
    stage.work("Ann", "lever");
    let mut words = Vec::new();
    for _ in 0..1500 {
        stage.app.update();
        words.push(stage.word("gate"));
    }
    assert!(!words.contains(&"open".to_string()));
    let events = stage.events();
    assert!(events.iter().any(|e| e.what == What::GaveIn), "{events:?}");
    let gave = events.iter().filter(|e| e.what == What::GaveIn).count();
    assert_eq!(
        gave, 3,
        "a lever left on is asked three times, not for ever"
    );
    assert!(stage.why("gate").contains("ask it again"));
    // It is back where it came from, by its body and not by its word.
    assert_eq!(stage.word("gate"), "closed");
    assert!(stage.at("Gate").x.abs() < 0.06, "{:?}", stage.at("Gate"));
    // Out of the way with the pillar, it opens when it is asked again.
    stage.put("Pillar", [0.0, -20.0, 0.0]);
    stage.wait(0.2);
    stage.work("Ann", "lever");
    stage.wait(0.3);
    stage.work("Ann", "lever");
    stage.wait(3.0);
    assert_eq!(stage.word("gate"), "open");
    assert!((stage.at("Gate").x - 2.2).abs() < 0.06);
}

#[test]
fn a_gate_told_to_stop_waits_for_a_reset() {
    let (project, root) = gated(|scene, machine| {
        slab(scene, "Pillar", [1.6, 0.0, -0.6], [2.0, 2.0, -0.2]);
        if let Does::Mover(mover) = &mut machine.part_mut("gate").unwrap().does {
            mover.stuck = Stuck::LetGo;
        }
    });
    let mut stage = Stage::of(project, &root);
    stage.work("Ann", "lever");
    stage.wait(5.0);
    assert_eq!(stage.word("gate"), "stuck");
    assert!(stage.why("gate").contains("held up"));
    stage.put("Pillar", [0.0, -20.0, 0.0]);
    stage.wait(1.0);
    assert_eq!(stage.word("gate"), "stuck");
    let root = stage.root.clone();
    stage.verb("Ann", "reset_part", vec!["gate".into(), root.into()]);
    stage.wait(4.0);
    assert_eq!(stage.word("gate"), "open");
}

#[test]
fn only_who_may_and_is_near_enough_works_a_lever() {
    let (project, root) = gated(|scene, machine| {
        scene.add_actor(person("Eve", [2.8, 0.0, -2.4]));
        if let Does::Control(control) = &mut machine.part_mut("lever").unwrap().does {
            control.who = "Ann, Bob".into();
        }
        machine.who = "Ann".into();
    });
    let mut stage = Stage::of(project, &root);
    assert!(
        stage
            .ask("Bob", "work", "lever", "", 1, 0)
            .contains("too far away")
    );
    assert!(
        stage
            .ask("Eve", "work", "lever", "", 1, 0)
            .contains("may not")
    );
    assert!(
        stage
            .ask("Bob", "reset", "gate", "", 2, 0)
            .contains("may not")
    );
    assert_eq!(stage.word("lever"), "off");
    // Nearer it works, and the first no still stands for the first number.
    stage.put("Bob", [1.4, 1.0, -2.8]);
    assert!(
        stage
            .ask("Bob", "work", "lever", "", 1, 0)
            .contains("too far away")
    );
    assert_eq!(stage.ask("Bob", "work", "lever", "", 3, 0), "");
    assert_eq!(stage.word("lever"), "on");
    // The same number again changes nothing.
    assert_eq!(stage.ask("Bob", "work", "lever", "", 3, 0), "");
    assert_eq!(stage.word("lever"), "on");
}

#[test]
fn what_is_gone_is_unknown_and_never_shut() {
    let (project, root) = gated(|_, _| {});
    let mut stage = Stage::of(project, &root);
    let gate = stage.id("Gate");
    let mut effects = stage.app.world_mut().resource_mut::<PendingEffects>();
    effects.0.push(Effect::DeleteActor { actor: gate });
    stage.wait(0.2);
    assert_eq!(stage.word("gate"), "gone");
    stage.work("Ann", "lever");
    stage.wait(3.0);
    assert_ne!(stage.word("gate"), "open");
    assert_ne!(stage.word("gate"), "closed");
}

#[test]
fn wiring_that_changed_turns_down_what_was_worked_out_before() {
    let (project, root) = gated(|_, machine| machine.live_wires = true);
    let mut stage = Stage::of(project, &root);
    let seen = sense::read(|s| s.machines.views[&root].wiring);
    stage.verb(
        "Ann",
        "set_wire",
        vec!["cut".into(), "lever_gate".into(), root.clone().into()],
    );
    assert!(
        stage
            .ask("Ann", "work", "lever", "", 1, seen)
            .contains("wiring changed")
    );
    let now = sense::read(|s| s.machines.views[&root].wiring);
    assert_eq!(stage.ask("Ann", "work", "lever", "", 2, now), "");
    stage.wait(2.5);
    assert_eq!(stage.word("gate"), "closed", "a cut wire carries nothing");
    stage.verb(
        "Ann",
        "set_wire",
        vec!["mend".into(), "lever_gate".into(), root.into()],
    );
    stage.wait(2.5);
    assert_eq!(stage.word("gate"), "open");
}

#[test]
fn an_edit_while_it_runs_keeps_what_still_fits() {
    let (project, root) = gated(|_, _| {});
    let mut stage = Stage::of(project, &root);
    stage.work("Ann", "lever");
    stage.wait(3.0);
    assert_eq!(stage.word("gate"), "open");
    let mut actor = stage.engine().actor(&root).unwrap().clone();
    let machine = actor.components.machine_mut().unwrap();
    machine.revision += 1;
    machine.part_mut("gate").unwrap().label = "Big gate".into();
    stage.engine().set_live(actor);
    stage.app.update();
    assert_eq!(stage.word("gate"), "unknown", "nobody measured it since");
    stage.wait(0.6);
    assert_eq!(
        (stage.word("lever"), stage.word("gate")),
        ("on".into(), "open".into())
    );
    // One that no longer works stops the machine and leaves the gate be.
    let mut actor = stage.engine().actor(&root).unwrap().clone();
    let machine = actor.components.machine_mut().unwrap();
    machine.wires[0].from.part = "nobody".into();
    stage.engine().set_live(actor);
    stage.wait(0.5);
    let view = sense::read(|s| s.machines.views[&root].clone());
    assert!(view.trouble.contains("nobody"), "{view:?}");
    assert!((stage.at("Gate").x - 2.2).abs() < 0.06);
}

#[test]
fn the_wrong_crate_holds_nothing_down() {
    let (project, root) = gated(|scene, machine| {
        use kits::{Kit, Spot};
        let library = PhysicsSettings::default().materials;
        let root = scene
            .actors
            .iter()
            .find(|a| a.name == "Way")
            .unwrap()
            .id
            .clone();
        let spot = |x: f32| Spot {
            at: [x, 0.0, -7.0],
            turn: 0.0,
        };
        let made = kits::add(
            scene,
            &library,
            &root,
            Kit::Plate { wide: 1.2 },
            "Plate",
            spot(5.0),
        );
        let plate = kits::join(machine, "Plate", &made.unwrap()).unwrap();
        if let Does::Plate(plate) = &mut machine.part_mut(&plate).unwrap().does {
            plate.takes = "Red crate".into();
        }
        for (name, x) in [("Red crate", 1.0), ("Blue crate", 3.0)] {
            kits::add(scene, &library, &root, Kit::Crate, name, spot(x)).unwrap();
        }
    });
    let mut stage = Stage::of(project, &root);
    assert_eq!(stage.word("plate"), "off");
    stage.put("Blue crate", [5.0, 0.5, -7.0]);
    stage.wait(1.0);
    assert_eq!(stage.word("plate"), "off", "it is the wrong one");
    stage.put("Blue crate", [3.0, 0.5, -7.0]);
    stage.put("Red crate", [5.0, 0.5, -7.0]);
    stage.wait(1.0);
    assert_eq!(stage.word("plate"), "on");
    stage.put("Red crate", [1.0, 0.5, -7.0]);
    stage.wait(1.0);
    assert_eq!(stage.word("plate"), "off");
}

/// A lift by itself, sent by asks.
fn lifted() -> (Project, String) {
    use kits::{Kit, Spot};
    gated(|scene, machine| {
        let library = PhysicsSettings::default().materials;
        let root = scene
            .actors
            .iter()
            .find(|a| a.name == "Way")
            .unwrap()
            .id
            .clone();
        let kit = Kit::Lift {
            wide: 2.4,
            deep: 2.4,
            rise: 3.0,
        };
        let spot = Spot {
            at: [-5.0, 0.0, 7.0],
            turn: 0.0,
        };
        let made = kits::add(scene, &library, &root, kit, "Lift", spot).unwrap();
        kits::join(machine, "Lift", &made).unwrap();
        machine.saves = true;
    })
}

#[test]
fn a_lift_does_not_come_down_on_anyone() {
    let (project, root) = lifted();
    let mut stage = Stage::of(project, &root);
    assert_eq!(stage.ask("Ann", "send", "lift", "up", 1, 0), "");
    stage.wait(4.0);
    assert_eq!(stage.word("lift"), "up");
    stage.put("Bob", [-5.0, 1.0, 7.0]);
    stage.wait(0.2);
    assert_eq!(stage.ask("Ann", "send", "lift", "down", 2, 0), "");
    let mut lowest = f32::MAX;
    for _ in 0..500 {
        stage.app.update();
        lowest = lowest.min(stage.at("Lift").y);
    }
    // Bob is some 1.8 m tall, and the floor of the lift 0.2 m thick.
    assert!(lowest > 1.75, "it came down to {lowest}");
    let events = stage.events();
    assert!(
        events.iter().any(|e| e.text.contains("held up by Bob")),
        "{events:?}"
    );
    assert_eq!(stage.word("lift"), "up");
    stage.put("Bob", [-9.0, 1.0, -7.0]);
    stage.wait(0.2);
    assert_eq!(stage.ask("Ann", "send", "lift", "down", 3, 0), "");
    stage.wait(4.0);
    assert_eq!(stage.word("lift"), "down");
}

#[test]
fn a_ride_that_was_called_back_ends_where_it_began() {
    let (project, root) = lifted();
    let mut stage = Stage::of(project, &root);
    stage.ask("Ann", "send", "lift", "up", 1, 0);
    stage.wait(1.0);
    assert_eq!(stage.word("lift"), "moving");
    assert_eq!(stage.ask("Ann", "call back", "lift", "", 2, 0), "");
    stage.wait(4.0);
    assert_eq!(stage.word("lift"), "down");
    // The first number still answers as it did, and doesn't send it again.
    assert_eq!(stage.ask("Ann", "send", "lift", "up", 1, 0), "");
    stage.wait(1.0);
    assert_eq!(stage.word("lift"), "down");
}

#[test]
fn a_saved_machine_goes_on_where_it_was_left() {
    let dir = std::env::temp_dir().join(format!("blockloom-machines-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("slot.json");
    let (project, root) = lifted();
    {
        let mut stage = Stage::of(project.clone(), &root);
        stage.engine().save_path = file.clone();
        stage.work("Ann", "lever");
        stage.wait(3.0);
        stage.ask("Ann", "send", "lift", "up", 7, 0);
        // The game ends with the lift on its way.
        stage.wait(1.0);
        assert_eq!(stage.word("lift"), "moving");
    }
    let saved = blockloom_core::save::read(&file).unwrap();
    assert!(saved.machines.contains_key(&root));
    let mut stage = Stage::of(project, &root);
    {
        let mut engine = stage.engine();
        engine.save_path = file.clone();
        engine.save_data = saved;
        engine.save_serial += 1;
    }
    stage.app.update();
    assert_eq!(stage.word("lift"), "unknown");
    stage.wait(5.0);
    assert_eq!(
        (stage.word("lever"), stage.word("gate")),
        ("on".into(), "open".into())
    );
    assert!((stage.at("Gate").x - 2.2).abs() < 0.06);
    assert_eq!(stage.word("lift"), "up");
    // The ask that was answered before is still known.
    assert_eq!(stage.ask("Ann", "send", "lift", "up", 7, 0), "");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_wheel_turns_a_bridge_on_its_shaft() {
    use kits::{Kit, Spot};
    let (project, root) = gated(|scene, machine| {
        let library = PhysicsSettings::default().materials;
        let root = scene
            .actors
            .iter()
            .find(|a| a.name == "Way")
            .unwrap()
            .id
            .clone();
        let mut add = |label: &str, x: f32| {
            let kit = Kit::Turntable {
                long: 3.0,
                wide: 1.0,
                open: 90.0,
            };
            let spot = Spot {
                at: [x, 1.0, 7.0],
                turn: 0.0,
            };
            let made = kits::add(scene, &library, &root, kit, label, spot).unwrap();
            kits::join(machine, label, &made).unwrap()
        };
        let (wheel, bridge) = (add("Wheel", -5.0), add("Bridge", 5.0));
        machine.wire((&wheel, "shaft"), (&bridge, "follow"));
        machine.wires.last_mut().unwrap().ratio = 0.5;
        if let Does::Mover(mover) = &mut machine.part_mut(&bridge).unwrap().does {
            mover.stops[1].at = 45.0;
        }
    });
    let mut stage = Stage::of(project, &root);
    assert_eq!(stage.word("bridge"), "away");
    assert_eq!(stage.ask("Ann", "send", "wheel", "across", 1, 0), "");
    stage.wait(5.0);
    assert_eq!(
        (stage.word("wheel"), stage.word("bridge")),
        ("across".into(), "across".into())
    );
    // The bridge isn't sent by itself.
    assert!(
        stage
            .ask("Ann", "send", "bridge", "away", 2, 0)
            .contains("goes by its signal")
    );
}

#[test]
fn a_game_with_no_machine_has_none_running() {
    let project = grounds();
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
    for _ in 0..30 {
        app.update();
    }
    let machines = app.world().resource::<Machines>();
    assert!(machines.all.is_empty() && machines.log.is_empty() && machines.revision <= 1);
    assert!(sense::read(|s| s.machines.views.is_empty()));
}

// ─── The sample ─────────────────────────────────────────────────────────────

/// The gatehouse as the editor makes it, with its rails baked in a folder.
fn gatehouse() -> (Project, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut project =
        blockloom_core::physics::sample::build("gatehouse", "Gatehouse", Mode::ThreeD).unwrap();
    let scene = project.active_scene_mut();
    for actor in &mut scene.actors {
        if let Some(corridor) = actor.components.corridor_mut() {
            let done = corridor.settle(dir.path(), blockloom_core::corridor::Look::Source);
            assert_eq!(done, blockloom_core::corridor::Settled::Baked);
        }
    }
    let root = scene
        .actors
        .iter()
        .find(|a| a.components.machine().is_some());
    let root = root.unwrap().id.clone();
    (project, root, dir)
}

#[test]
fn a_body_gets_all_the_way_through_the_gatehouse() {
    use blockloom_core::machine::{compile, solve};
    let (project, root, dir) = gatehouse();
    let machine = project.actor(&root).unwrap().components.machine().unwrap();
    let (plan, warnings) = compile(machine).unwrap_or_else(|t| panic!("{t:#?}"));
    let verdict = solve::solve(&plan, solve::Tags::of(machine), solve::Budget::default());
    eprintln!("{} states, {:?}", verdict.states, verdict.troubles(&plan));
    eprintln!("{}", solve::tell(&plan, &verdict.steps));
    assert!(verdict.holds() && verdict.complete, "{verdict:#?}");
    assert!(warnings.is_empty(), "{warnings:?}");
    let trial = trial::play(&project, Some(dir.path()), &root, &verdict.steps).unwrap();
    for step in &trial.steps {
        eprintln!("{:5.1} s {} {}", step.seconds, step.step, step.why);
    }
    assert!(trial.through, "{}\n{:#?}", trial.why, trial.events);
    assert_eq!(trial.broken, 0);
}

impl Stage {
    fn key(&mut self, key: &str) {
        let event = blockloom_core::vm::Event::Key(key.into());
        self.engine().fire(event);
        self.wait(0.1);
    }

    /// The player goes to `to` in steps small enough to carry something.
    fn go(&mut self, to: [f32; 3]) {
        let from = self.at("Player");
        for n in 1..=40 {
            let at = from.lerp(Vec3::from(to), n as f32 / 40.0);
            self.put("Player", at.to_array());
            self.app.update();
        }
        self.wait(0.6);
    }
}

/// Played with its own keys and blocks: the stone, the wrong crate and the
/// right one, then left and come back to.
#[test]
fn the_gatehouse_is_played_with_its_own_keys() {
    let (project, root, dir) = gatehouse();
    let file = dir.path().join("slot.json");
    let on = |project: Project| {
        let mut stage = Stage::of(project, &root);
        stage.engine().project_dir = Some(dir.path().to_path_buf());
        // There is no camera without a window. This one looks down the level.
        let mut sensors = blockloom_core::sense::Sensors::default();
        sensors.camera.forward = [0.0, 0.0, -1.0];
        blockloom_core::sense::publish(sensors);
        stage.wait(0.1);
        stage
    };
    let mut stage = on(project.clone());
    stage.engine().save_path = file.clone();
    // Out of reach of everything, E does nothing.
    stage.key("e");
    assert_eq!(stage.word("gate_lever"), "off");
    stage.key("b");
    stage.wait(1.0);
    stage.go([2.3, 0.95, 2.8]);
    stage.key("e");
    assert_eq!(stage.word("gate_lever"), "on");
    let mut held = false;
    for _ in 0..18 {
        stage.wait(0.5);
        let gate = stage.at("Gate").x;
        assert!(gate < 1.4, "it went through a stone: {gate}");
        assert_ne!(stage.word("gate"), "open");
        held |= stage.why("gate").contains("held up");
    }
    assert!(held, "nothing said why it doesn't open");
    stage.key("b");
    stage.wait(12.0);
    assert_eq!(stage.word("gate"), "open");

    let crate_room = [0.0, 0.95, -4.0];
    stage.go(crate_room);
    // Both crates handle F. Approach Blue from the east, out of Red's reach.
    stage.go([6.0, 0.95, -2.5]);
    for (name, other, offset, word) in [
        ("Blue crate", "Red crate", 1.1, "closed"),
        ("Red crate", "Blue crate", 0.0, "open"),
    ] {
        let at = stage.at(name);
        stage.go([at.x + offset, 0.95, at.z + 1.2]);
        let player = stage.at("Player");
        assert!(stage.at(name).distance(player) < 2.0, "{name} out of reach");
        assert!(stage.at(other).distance(player) >= 2.0, "{other} in reach");
        stage.key("f");
        stage.wait(0.6);
        let ahead = stage.at(name) - stage.at("Player");
        assert!(ahead.length() < 2.0 && ahead.y > -0.2, "{name} {ahead}");
        stage.go([-3.2, 0.95, -5.0]);
        stage.key("f");
        stage.wait(3.0);
        assert_eq!(stage.word("crate_door"), word, "{name}");
        if word == "closed" {
            stage.key("f");
            stage.go(crate_room);
            stage.go([6.0, 0.95, -1.5]);
            stage.key("f");
        }
    }
    drop(stage);

    let saved = blockloom_core::save::read(&file).unwrap();
    let mut stage = on(project);
    {
        let mut engine = stage.engine();
        engine.save_path = file.clone();
        engine.save_data = saved;
        engine.save_serial += 1;
    }
    stage.wait(6.0);
    assert_eq!(stage.word("gate_lever"), "on");
    assert_eq!(stage.word("gate"), "open");
    // The crate is back where the level has it, so its door is shut.
    assert_eq!(stage.word("crate_door"), "closed");
}

/// What the plan can't know, such as a thing standing in the way of a gate, the walk finds and says.
#[test]
fn a_walk_says_what_the_plan_could_not_know() {
    use blockloom_core::machine::{compile, solve};
    let (project, root) = gated(|scene, machine| {
        slab(scene, "Pillar", [1.6, 0.0, -0.6], [2.0, 2.0, -0.2]);
        machine.start = "yard".into();
        for (id, z) in [("yard", -4.0), ("hall", 4.0)] {
            let mark = kits::place_marker(id, [0.0, 0.0, z].into(), "");
            machine.places.push(Place {
                id: id.into(),
                actor: scene.add_actor(mark),
                ..Place::default()
            });
        }
        machine.ways.push(Way {
            id: "through".into(),
            from: "yard".into(),
            to: "hall".into(),
            when: vec![Term::new("gate", "open")],
            ..Way::default()
        });
        machine.goal = vec![Term::new("hall", "here")];
    });
    let machine = project.actor(&root).unwrap().components.machine().unwrap();
    let (plan, _) = compile(machine).unwrap_or_else(|t| panic!("{t:#?}"));
    let verdict = solve::solve(&plan, solve::Tags::of(machine), solve::Budget::default());
    assert!(!verdict.steps.is_empty(), "{verdict:?}");
    let trial = play(&project, None, &root, &verdict.steps).unwrap();
    assert!(!trial.through);
    assert!(trial.why.contains("Gate isn't open"), "{}", trial.why);
    assert!(trial.why.contains("ask it again"), "{}", trial.why);
}

/// Two copies of a prefab are two machines, and each moves its own gate where
/// it stands.
#[test]
fn copies_of_a_prefab_are_machines_of_their_own() {
    use blockloom_core::prefab;
    let (mut project, root) = gated(|_, machine| {
        if let Some(Does::Control(lever)) = machine.part_mut("lever").map(|p| &mut p.does) {
            lever.reach = 0.0;
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let scene = project.active_scene_mut();
    let (ours, others): (Vec<Actor>, Vec<Actor>) = (scene.actors.drain(..))
        .partition(|a| a.id == root || a.components.parent() == Some(root.as_str()));
    let (first, rest) = ours.split_first().unwrap();
    assert_eq!(first.id, root);
    let children: Vec<Actor> = (rest.iter().cloned())
        .map(|mut child| {
            child.components.set_parent(&root);
            child
        })
        .collect();
    prefab::write_members(dir.path(), "gate.blockprefab", first, &children).unwrap();
    let members = prefab::read_members(dir.path(), "gate.blockprefab").unwrap();
    scene.actors = others;
    let mut roots = Vec::new();
    for (n, x) in [("a", 0.0), ("b", 40.0)] {
        let mut made = 0;
        let mut copy = prefab::instantiate(&members, &Default::default(), || {
            made += 1;
            format!("{n}{made}")
        });
        for actor in &mut copy {
            actor.components.placement_mut().position[0] += x;
            actor.name = format!("{} {n}", actor.name);
        }
        roots.push(copy[0].id.clone());
        scene.actors.extend(copy);
    }
    let mut stage = Stage::of(project, &roots[1]);
    assert_eq!(stage.word("gate"), "closed");
    let stood = [stage.at("Gate a"), stage.at("Gate b")];
    assert!((stood[1].x - stood[0].x - 40.0).abs() < 0.05, "{stood:?}");
    assert_eq!(stage.ask("Bob", "work", "lever", "", 1, 0), "");
    stage.wait(4.0);
    assert_eq!(stage.word("gate"), "open");
    let now = [stage.at("Gate a"), stage.at("Gate b")];
    assert!((now[1].x - stood[1].x - 2.2).abs() < 0.06, "{now:?}");
    assert!(now[0].distance(stood[0]) < 0.02, "{now:?}");
    stage.root.clone_from(&roots[0]);
    assert_eq!(stage.word("gate"), "closed");
}
