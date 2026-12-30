//! Drive the reopened project with keys and its game pack with button hats.

use blockloom_core::{
    components::ActorComponent,
    living::{Providers, World, sense},
    matter::Field,
    pack::GamePack,
    physics::{BodyType, ColliderShape, ColliderSpec, sample},
    project::{Project, create_project, read_project_dir},
    scene::Mode,
    terrain::store::{self, Grid, GridKind},
    ui::UiProp,
    verbs::args_of,
    vm::{Effect, Event, Vm},
};
use std::sync::{Arc, Mutex};

fn run(project: &Project, use_buttons: bool) -> Vec<Field> {
    let world = World::new(&project.living, &Providers::default()).unwrap();
    let live = Arc::new(Mutex::new(world));
    sense::update(|s| s.world = Some(live.clone()));
    let mut vm = Vm::new();
    vm.load(project);
    vm.fire(Event::Started);
    let mut trace = vec![];
    let mut clay = vec![];
    let mut kiln = vec![];
    let mut prompts = vec![];
    for frame in 1..=570 {
        if let Some((_, letter, button)) = [
            (6, "v", "valve"),
            (174, "d", "dig"),
            (180, "h", "heat"),
            (345, "r", "return"),
        ]
        .into_iter()
        .find(|&(at, ..)| at == frame)
        {
            vm.fire(if use_buttons {
                Event::UiClicked { id: button.into() }
            } else {
                Event::Key(letter.into())
            });
        }
        let mut effects = vec![];
        vm.tick(f64::from(frame) / 60., &mut effects);
        let mut world = live.lock().unwrap();
        for effect in effects {
            match effect {
                Effect::Error { message, .. } => panic!("Frame {frame}: {message}"),
                Effect::Verb { actor, verb, args } => {
                    let cmd = sense::asked(&world, &verb, &actor, &args_of(&args)).unwrap();
                    let answer = world.ask(cmd);
                    assert_eq!(sense::said(&answer), "", "{answer:?}");
                }
                Effect::SetColor { actor, color } => {
                    match project.actor(&actor).unwrap().name.as_str() {
                        "Clay" => clay.push(color),
                        "Kiln" => kiln.push(color),
                        _ => {}
                    }
                }
                Effect::SetUiProp {
                    id,
                    prop: UiProp::Text,
                    value,
                } if id == "Task" => {
                    prompts.push(value.as_text());
                }
                _ => {}
            }
        }
        if frame % 3 == 0 {
            assert_eq!(world.pass(1), 1);
            assert_eq!(world.catch_up().behind, 0);
            world.audit().unwrap();
            let field = world.materials().unwrap();
            assert_eq!(
                field
                    .inventories()
                    .iter()
                    .map(|cell| cell.water)
                    .sum::<u32>(),
                10000
            );
            trace.push(field.clone());
        }
    }
    sense::update(|s| *s = Default::default());
    // No Rapier or contact events in this VM. Inventory alone cannot win.
    assert_eq!(vm.variables().globals["delivered"].as_number().unwrap(), 0.);
    prompts.dedup();
    assert_eq!(
        prompts,
        [
            "Open the valve to lift the gold parcel.",
            "Lift the parcel to the green marks.",
            "Pumping water back to the left tank.",
            "Water returned. Open the valve to play again.",
        ]
    );
    assert_eq!(clay, ["#663E36", "#C7794D"]);
    assert_eq!(kiln, ["#FF5728", "#67443F"]);
    assert_eq!(trace[55].inventories()[2].water, 0);
    assert!(trace[55].inventories()[1].water > 4900);
    let spec = project.living.materials.as_ref().unwrap();
    assert_eq!(trace[86].read(spec, "bank", "wet"), Some(1));
    assert_eq!(trace[86].read(spec, "bank", "failed"), Some(0));
    assert_eq!(trace[105].read(spec, "bank", "failed"), Some(1));
    // Failure is sampled after inflow. The plug closes on the next interval,
    // and removing the load during pumping must not reopen the cut.
    let failed = trace
        .iter()
        .position(|f| f.read(spec, "bank", "failed") == Some(1))
        .unwrap();
    let at = &trace[failed];
    assert_eq!(at.inventories()[2].water, 720);
    assert!(at.inventories()[2].open);
    assert_eq!(at.topology, 2);
    let after = &trace[failed + 1];
    assert_eq!(after.inventories()[2].water, 720);
    assert_eq!(after.topology, 3);
    assert!(trace[failed + 1..].iter().all(|f| !f.inventories()[2].open));
    assert_eq!(trace[189].topology, 4);
    assert_eq!(trace[189].inventories()[0].water, 10000);
    trace
}

#[test]
fn sluice_yard_keeps_its_drives_and_controls_after_reopen() {
    blockloom_core::init();
    let sample = sample::build("sluice-yard", "Sluice yard", Mode::ThreeD).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let folder = create_project(&sample, dir.path()).unwrap();
    let project = read_project_dir(&folder).unwrap();
    assert_eq!(project.living, sample.living);
    let field = project.living.materials.as_ref().unwrap();
    field.validate_project(&project).unwrap();
    assert_eq!(field.bindings.len(), 6);
    for drive in &field.bindings {
        let actor = project.actor(&drive.actor).unwrap();
        if matches!(actor.name.as_str(), "Lift" | "Dam" | "Clay" | "Kiln") {
            assert_eq!(
                actor.components.rigidbody().unwrap().body_type,
                BodyType::Kinematic
            );
            assert!(
                actor
                    .components
                    .colliders()
                    .any(|c| !c.trigger && c.enabled)
            );
        }
    }
    let keyboard = run(&project, false);
    let path = dir.path().join("yard.pack");
    GamePack::new(project).write(&path).unwrap();
    let mut pack = GamePack::read(&path).unwrap();
    assert_eq!(pack.project.living, sample.living);
    assert_eq!(keyboard, run(&pack.project, true));

    // A material drive must never take ownership of the free payload.
    let cargo = pack
        .project
        .actors
        .iter()
        .find(|a| a.name == "Parcel")
        .unwrap()
        .id
        .clone();
    pack.project.living.materials.as_mut().unwrap().bindings[0].actor = cargo;
    assert!(pack.write(&path).unwrap_err().contains("Parcel"));
    assert_eq!(GamePack::read(&path).unwrap().project.living, sample.living);
}

#[test]
fn survey_support_is_a_single_static_owner_and_requires_its_named_grids() {
    blockloom_core::init();
    let mut project = sample::build("sluice-yard", "Survey", Mode::ThreeD).unwrap();
    let mut spec = project.living.materials.clone().unwrap();
    let [id] = spec.terrain_supports.as_slice() else {
        panic!("expected one survey plot")
    };
    let id = id.clone();
    let plot = project.actor(&id).unwrap();
    let mut terrain = plot.components.terrain().unwrap().clone();
    let duplicate = plot.clone();
    assert!(plot.components.colliders().next().is_none());
    spec.validate_project(&project).unwrap();
    project.actors.push(duplicate);
    assert!(spec.validate_project(&project).is_err());
    project.actors.pop();
    spec.terrain_supports.push(id.clone());
    assert!(spec.validate_project(&project).is_err());
    spec.terrain_supports.pop();
    let old = std::mem::replace(&mut spec.bindings[0].actor, id.clone());
    assert!(spec.validate_project(&project).is_err());
    spec.bindings[0].actor = old;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let heights = Grid::new(GridKind::Height16, terrain.resolution);
    let mut holes = Grid::new(GridKind::Mask8, terrain.resolution);
    terrain.heights = store::save(root, &heights).unwrap();
    terrain.holes = store::save(root, &holes).unwrap();
    assert!(store::support_grids(None, &terrain).is_err());
    assert!(store::support_grids(Some(root), &terrain).is_ok());
    std::mem::swap(&mut terrain.holes, &mut terrain.heights);
    assert!(store::support_grids(Some(root), &terrain).is_err());
    std::mem::swap(&mut terrain.holes, &mut terrain.heights);
    holes.bytes[0] = 255;
    let other = store::save(root, &holes).unwrap();
    let path = |name: &str| store::dir(root).join(format!("{name}.json"));
    std::fs::copy(path(&other), path(&terrain.holes)).unwrap();
    assert!(store::support_grids(Some(root), &terrain).is_err());

    let library = project.physics.materials.clone();
    project
        .add_collider(
            &id,
            ColliderSpec::new(ColliderShape::Box { size: [1.; 3] }),
            &library,
        )
        .unwrap();
    assert!(spec.validate_project(&project).is_err());
    let actor = project.actor_mut(&id).unwrap();
    actor.components.remove("Collider");
    terrain.collision = false;
    actor.components.insert(ActorComponent::Terrain { terrain });
    assert!(spec.validate_project(&project).is_err());
}

#[test]
fn drives_cannot_outlive_their_scene_or_change_timebase() {
    blockloom_core::init();
    let mut project = sample::build("sluice-yard", "Lift", Mode::ThreeD).unwrap();
    let spec = project.living.materials.clone().unwrap();
    spec.validate_project(&project).unwrap();
    let id = &spec.bindings[0].actor;
    project
        .actor_mut(id)
        .unwrap()
        .components
        .insert(ActorComponent::Persist);
    assert!(spec.validate_project(&project).is_err());
    project.actor_mut(id).unwrap().components.remove("Persist");
    let id = &spec.terrain_supports[0];
    project
        .actor_mut(id)
        .unwrap()
        .components
        .insert(ActorComponent::Persist);
    assert!(spec.validate_project(&project).is_err());
    project.actor_mut(id).unwrap().components.remove("Persist");
    let rate = project.world.fixed_rate;
    project.add_scene("Second", Some(Mode::ThreeD));
    project.scenes[1].world.fixed_rate = rate;
    spec.validate_clock(&project, &project.living.clock)
        .unwrap();
    project.scenes[1].world.fixed_rate = rate * 2.;
    assert!(
        spec.validate_clock(&project, &project.living.clock)
            .is_err()
    );
}

#[test]
fn build_checks_the_support_grids_before_touching_the_destination() {
    use blockloom_core::build;
    blockloom_core::init();
    let mut project = sample::build("sluice-yard", "Survey", Mode::ThreeD).unwrap();
    let plot = project.living.materials.as_ref().unwrap().terrain_supports[0].clone();
    let actor = project.actor_mut(&plot).unwrap();
    let mut terrain = actor.components.terrain().unwrap().clone();
    terrain.holes = "a".repeat(24);
    actor.components.insert(ActorComponent::Terrain { terrain });
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out");
    let result = build::build(
        &project,
        dir.path(),
        build::target("x86_64-unknown-linux-gnu").unwrap(),
        &dir.path().join("player"),
        &output,
        Default::default(),
    );
    assert!(
        result
            .unwrap_err()
            .contains("Survey plot needs its terrain grids")
    );
    assert!(!output.exists());
    project
        .living
        .materials
        .as_mut()
        .unwrap()
        .terrain_supports
        .clear();
    store::check_supports(&project, Some(dir.path())).unwrap();
}
