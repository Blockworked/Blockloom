use super::*;
use bevy::ecs::system::RunSystemOnce;
use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
use blockloom_core::project::Project;
use blockloom_core::value::Value;
use std::path::Path;

fn project() -> Project {
    let mut p = Project::starter("Actor lifetime", Mode::TwoD);
    let first = p.active_scene.clone();
    p.scenes[0].name = "Landing".into();
    p.add_scene("Cave", Some(Mode::TwoD));
    p.active_scene = first;
    for (scene, x) in p.scenes.iter_mut().zip([25., 75.]) {
        scene.world.gravity = [0.; 3];
        let mut maker = Actor::blank("Maker", Mode::TwoD);
        if scene.name == "Cave" {
            maker.name = "~2".into();
        }
        maker.graph.push_strand(Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(K::WhenSceneStarts),
                Instruction::new(K::CreateActor {
                    name: Value::text(scene.name.clone()),
                    x: Value::number(x),
                    y: Value::number(10.),
                    z: Value::number(0.),
                }),
                Instruction::new(K::CreateClone { of: String::new() }),
            ],
        ));
        maker.graph.push_strand(Strand::with_instructions(
            0,
            240,
            vec![
                Instruction::new(K::WhenClicked),
                Instruction::new(K::CreateClone { of: String::new() }),
                Instruction::new(K::DeleteActor {
                    target: Value::text(""),
                }),
            ],
        ));
        scene.actors = vec![maker];
    }
    p
}

fn launch(project: &Project, library: Option<&Path>, keep: bool) -> App {
    let (_, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::TwoD);
    engine.project = project.clone();
    engine.vm.load(project);
    engine.logic = library.map(|dir| crate::logic::LoadedLogic::load(dir).unwrap());
    let mut app = crate::simulation::headless(engine, Mode::TwoD, true);
    for _ in 0..5 {
        app.update();
    }
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        assert_eq!(engine.logic.is_some(), library.is_some());
        assert_eq!(engine.spawned["~1"].name, "Landing");
        assert!(engine.clones.contains_key("~2"));
        engine
            .variables
            .write("~1", "charge", Evaluated::Number(8.));
        if keep {
            engine.attached.attach("~1", "Persist");
            engine.attached.attach("~2", "Persist");
        }
    }
    if keep && library.is_some() {
        let mut asked = crate::script::Asked::default();
        asked
            .created
            .push((project.actors[0].id.clone(), "Host".into(), [40., 10., 0.]));
        let mut effects = vec![];
        apply_script_asks(
            &mut app.world_mut().non_send_mut::<Engine>(),
            asked,
            &mut effects,
        );
        app.world_mut()
            .resource_mut::<PendingEffects>()
            .0
            .extend(effects);
        app.update();
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        assert_eq!(engine.spawned["~h1"].name, "Host");
        engine.attached.attach("~h1", "Persist");
    }
    app
}

fn switch(app: &mut App, scene: &str) {
    let mut errors = vec![];
    request_scene_switch(
        &mut app.world_mut().non_send_mut::<Engine>(),
        "",
        scene,
        "none",
        &mut errors,
    );
    assert!(errors.is_empty());
    for _ in 0..8 {
        app.update();
    }
    assert_eq!(
        app.world().non_send::<Engine>().project.active_scene().name,
        scene
    );
}

fn check_transitions(project: &Project, library: Option<&Path>) {
    let mut copies = launch(project, library, false);
    copies
        .world_mut()
        .non_send_mut::<Engine>()
        .fire(Event::Click { actor: "~2".into() });
    copies.update();
    let engine = copies.world().non_send::<Engine>();
    assert!(!engine.entities.contains_key("~2"));
    assert!(!engine.last_created.contains_key("~2"));
    assert!(engine.spec_of("~2").is_none());
    assert_eq!(engine.clones["~3"], project.actors[0].id);
    drop(copies);

    for keep in [false, true] {
        let mut app = launch(project, library, keep);
        switch(&mut app, "Cave");
        let engine = app.world().non_send::<Engine>();
        assert_eq!(engine.logic.is_some(), library.is_some() && !keep);
        assert_eq!(engine.spawned["~3"].name, "Cave");
        assert!(engine.clones.contains_key("~4"));
        assert!(!engine.entities.contains_key("~2"));
        assert!(resolve_actor(engine, "", "~2").is_none());
        assert!(engine.vm.actor_for("", "~2").is_none());
        blockloom_core::sense::read(|s| {
            assert_eq!(s.count_named("~2"), 2);
            assert!(s.find("~2").is_none());
            assert!(s.find_id("~2").is_none());
            assert!(s.find_id("~3").is_some());
        });
        assert_eq!(engine.entities.contains_key("~1"), keep);
        assert_eq!(engine.variables.read("~3", "charge"), Evaluated::Number(0.));
        if keep {
            if library.is_some() {
                assert_eq!(engine.vm.actor_for("", "Host").as_deref(), Some("~h1"));
                assert!(engine.entities.contains_key("~h1"));
            }
            assert_eq!(engine.vm.actor_for("", "Landing").as_deref(), Some("~1"));
            assert_eq!(engine.vm.actor_for("", "Cave").as_deref(), Some("~3"));
            assert_eq!(engine.variables.read("~1", "charge"), Evaluated::Number(8.));
            for (id, x) in [("~1", 25.), ("~3", 75.)] {
                let pose = app.world().get::<PhysicsPose>(engine.entities[id]).unwrap();
                assert_eq!(pose.0.translation.x, x);
            }
        }
        switch(&mut app, "Landing");
        let engine = app.world().non_send::<Engine>();
        assert_eq!(engine.logic.is_some(), library.is_some() && !keep);
        assert_eq!(engine.spawned["~5"].name, "Landing");
        assert!(engine.clones.contains_key("~6"));
        for old in ["~2", "~3", "~4"] {
            assert!(!engine.entities.contains_key(old));
            assert!(engine.vm.actor_for("", old).is_none());
        }
        if keep {
            assert_eq!(engine.vm.actor_for("", "~1").as_deref(), Some("~1"));
            assert_eq!(engine.vm.actor_for("", "~5").as_deref(), Some("~5"));
        }
    }

    let mut remote = launch(project, library, true);
    remote
        .world_mut()
        .run_system_once(
            |mut engine: NonSendMut<Engine>, poses: Query<&Transform, With<ActorId>>| {
                engine.authority = false;
                let had_logic = engine.logic.is_some();
                apply_remote_scene_switch(&mut engine, &poses, "Cave", None, 0.);
                assert_eq!(engine.project.active_scene().name, "Cave");
                assert_eq!(engine.logic.is_some(), had_logic);
                assert!(!engine.authority);
                assert!(!engine.scene_start_pending);
                assert!(engine.vm.pending_events().is_empty());
            },
        )
        .unwrap();
}

#[test]
fn duplicate_creations_keep_one_entity_per_live_id() {
    blockloom_core::init();
    let p = project();
    let mut app = launch(&p, None, false);
    let world = app.world_mut();
    let original = {
        let mut engine = world.non_send_mut::<Engine>();
        engine.authority = false;
        [engine.entities["~1"], engine.entities["~2"]]
    };
    let maker = &p.actors[0].id;
    world.resource_mut::<PendingEffects>().0.extend([
        Effect::CreateActor {
            actor: maker.clone(),
            id: "~1".into(),
            name: "Landing".into(),
            position: [25., 10., 0.],
        },
        Effect::CreateClone {
            actor: maker.clone(),
            clone: "~2".into(),
            of: maker.clone(),
        },
    ]);
    world.run_system_once(apply_lifetimes).unwrap();
    for (id, entity) in ["~1", "~2"].into_iter().zip(original) {
        let actual: Vec<_> = world
            .query::<(Entity, &ActorId)>()
            .iter(world)
            .filter_map(|(e, actor)| (actor.0 == id).then_some(e))
            .collect();
        assert_eq!(actual, [entity]);
        assert_eq!(world.non_send::<Engine>().entities[id], entity);
    }
}

#[test]
fn returning_a_persist_actor_to_its_home_scene_keeps_one_entity() {
    use blockloom_core::components::ActorComponent;

    blockloom_core::init();
    for mode in [Mode::TwoD, Mode::ThreeD] {
        let mut p = Project::starter("Return home", mode);
        let first = p.active_scene.clone();
        p.scenes[0].name = "Landing".into();
        let mut carrier = Actor::blank("Carrier", mode);
        carrier.components.insert(ActorComponent::Persist);
        let id = carrier.id.clone();
        p.actors = vec![carrier];
        p.add_scene("Cave", Some(mode));
        p.active_scene = first;
        let (_, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, mode);
        engine.vm.load(&p);
        engine.project = p;
        let mut app = crate::simulation::headless(engine, mode, true);
        for _ in 0..5 {
            app.update();
        }
        for scene in ["Cave", "Landing"] {
            switch(&mut app, scene);
            let world = app.world_mut();
            let entity = world.non_send::<Engine>().entities[&id];
            let actual: Vec<_> = world
                .query::<(Entity, &ActorId)>()
                .iter(world)
                .filter_map(|(e, actor)| (actor.0 == id).then_some(e))
                .collect();
            assert_eq!(actual, [entity], "{mode:?} {scene}");
        }
    }
}

#[test]
fn created_actors_survive_without_aliasing_retired_ids() {
    blockloom_core::init();
    check_transitions(&project(), None);
}

#[test]
fn native_scene_and_vm_fallback_share_one_actor_frontier() {
    if blockloom_core::script::toolchain_version().is_err() {
        return;
    }
    blockloom_core::init();
    let p = project();
    let root = std::env::temp_dir().join(format!("blockloom-actor-ids-{}", p.id));
    std::fs::create_dir(&root).unwrap();
    blockloom_core::codegen::compile_for(&p, &root, None).unwrap();
    check_transitions(&p, Some(&root));
    std::fs::remove_dir_all(root).unwrap();
}
