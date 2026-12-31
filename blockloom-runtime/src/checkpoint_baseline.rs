//! What ordinary variations, a Living restart and a scene change preserve.
use crate::engine::{ActorId, Engine, InsertEngine, PendingEffects};
use crate::{living, simulation, world};
use bevy::prelude::*;
use blockloom_core::components::ActorComponent;
use blockloom_core::living::{Providers, state::Holder, store::Store};
use blockloom_core::project::{Actor, Project};
use blockloom_core::save;
use blockloom_core::scene::Mode;
use blockloom_core::value::Evaluated;
use blockloom_core::vm::Effect;
use std::{env, fs, process::Command};

// The ordinary save resolver reads the environment. Never change it in a test thread.
fn isolated(name: &str, check: impl FnOnce()) {
    isolated_runs(name, 1, |_| check());
}

fn isolated_runs(name: &str, runs: usize, check: impl FnOnce(usize)) {
    let Ok(token) = env::var("BLOCKLOOM_BASELINE_CHILD") else {
        let token = blockloom_core::sync::new_session();
        let root = env::temp_dir().join(format!("loom-baseline-{token}"));
        fs::create_dir(&root).unwrap();
        for run in 0..runs {
            let status = Command::new(env::current_exe().unwrap())
                .args(["--exact", &format!("checkpoint_baseline::{name}")])
                .env("BLOCKLOOM_BASELINE_CHILD", &token)
                .env("BLOCKLOOM_BASELINE_RUN", run.to_string())
                .env("BLOCKLOOM_DATA_DIR", &root)
                .status()
                .unwrap();
            assert!(status.success() && root.join(format!("checked-{run}")).is_file());
        }
        fs::remove_dir_all(root).unwrap();
        return;
    };
    let root = env::temp_dir().join(format!("loom-baseline-{token}"));
    assert_eq!(blockloom_core::project::data_dir(), root.join("blockloom"));
    blockloom_core::init();
    let run: usize = env::var("BLOCKLOOM_BASELINE_RUN").unwrap().parse().unwrap();
    assert!(run < runs);
    check(run);
    fs::write(root.join(format!("checked-{run}")), name).unwrap();
}

fn loaded(project: &Project) -> Engine {
    let (_, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, project.world.mode);
    engine.project = project.clone();
    engine.vm.load(project);
    engine
}

fn select(app: &mut App, branch: Option<&'static str>) {
    #[cfg(feature = "workbench")]
    {
        use bevy::ecs::system::RunSystemOnce;
        use blockloom_protocol::WorkbenchCommand;
        app.world_mut()
            .run_system_once(
                move |mut engine: NonSendMut<Engine>, poses: Query<(&ActorId, &Transform)>| {
                    let mut host = crate::workbench::WorkbenchHost::default();
                    host.sync_from_project(&engine.project, 1);
                    let command = WorkbenchCommand::SetSaveBranch {
                        branch: branch.map(str::to_owned),
                    };
                    crate::workbench::handle_command(
                        &mut engine,
                        &mut host,
                        None,
                        None,
                        &poses,
                        command,
                        false,
                    );
                },
            )
            .unwrap();
    }
    #[cfg(not(feature = "workbench"))]
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.save_branch = branch.map(str::to_owned);
        world::load_saved_data(&mut engine);
    }
}

#[test]
fn ordinary_legacy_slots() {
    isolated_runs("ordinary_legacy_slots", 3, |run| {
        // Literal pre-checkpoint files, independent of today's serializer and path resolver.
        let mut project = Project::starter("Depot", Mode::TwoD);
        project.id = "bc24a7413a49475c997e3ba6e032a7df".into();
        project.create_global("stock").unwrap();
        let data = blockloom_core::project::data_dir();
        let dir = data.join("saves");
        let author = dir.join(format!("{}.json", project.id));
        let night = dir.join(format!("{}__night.json", project.id));
        let original = r#"{"globals":{"stock":{"kind":"Number","value":8.0}},"actors":{}}"#;
        let named = r#"{"globals":{"stock":{"kind":"Number","value":12.0}},"actors":{"former":{"flag":{"kind":"Bool","value":true}}},"encounter_credits":{"former":9}}"#;
        if run == 0 {
            fs::create_dir_all(&dir).unwrap();
            assert!(!author.exists() && !night.exists());
            fs::write(&author, original).unwrap();
            fs::write(&night, named).unwrap();
        }
        let mut engine = loaded(&project);
        world::load_saved_data(&mut engine);
        assert_eq!(engine.variables.read("", "stock"), Evaluated::Number(8.));
        assert_eq!(engine.save_path, author);
        assert_eq!(engine.save_slots, ["default", "night"]);
        world::apply_save_slot_switch(&mut engine, "", "NIGHT");
        assert_eq!(engine.save_path, night);
        assert_eq!(
            engine.variables.read("", "stock"),
            Evaluated::Number(if run == 0 { 12. } else { 13. })
        );
        if run == 0 {
            assert_eq!(fs::read_to_string(&night).unwrap(), named);
            engine.running = true;
            engine.variables.write("", "stock", Evaluated::Number(13.));
            let mut app = App::new();
            app.insert_engine(engine);
            app.insert_resource(PendingEffects(vec![Effect::SaveVariable {
                actor: String::new(),
                name: "stock".into(),
                clear: false,
            }]));
            app.add_systems(Update, world::apply_saved_data);
            app.update();
        }
        let saved = save::read(&night).unwrap();
        assert_eq!(saved.globals["stock"], Evaluated::Number(13.));
        assert_eq!(saved.actors["former"]["flag"], Evaluated::Bool(true));
        assert_eq!(saved.encounter_credits["former"], 9);
        assert_eq!(fs::read_to_string(&author).unwrap(), original);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert!(!data.join("checkpoints").exists());
    });
}

#[test]
fn save_variations() {
    isolated("save_variations", || {
        use blockloom_core::workbench::{WorkbenchMode, WorkbenchPolicy};
        let mut project = Project::starter("Depot", Mode::TwoD);
        project.create_global("stock").unwrap();
        project.workbench.mode = WorkbenchMode::FixedBrush;
        project.workbench.policy = WorkbenchPolicy::OwnerFork;
        let author = save::path(&project.id);
        let variant = save::slot_path_in(&project.id, Some("winter"), "default").unwrap();
        for (branch, before, after) in [
            (None, 0., 3.),
            (Some("winter"), 0., 9.),
            (None, 3., 4.),
            (Some("winter"), 9., 10.),
        ] {
            let mut app = App::new();
            app.insert_engine(loaded(&project));
            select(&mut app, branch);
            {
                let mut engine = app.world_mut().non_send_mut::<Engine>();
                assert_eq!(engine.save_branch.as_deref(), branch);
                assert_eq!(
                    engine.variables.read("", "stock"),
                    Evaluated::Number(before)
                );
                engine.running = true;
                engine
                    .variables
                    .write("", "stock", Evaluated::Number(after));
            }
            #[cfg(feature = "workbench")]
            {
                select(&mut app, Some("blocked"));
                assert_eq!(
                    app.world().non_send::<Engine>().save_branch.as_deref(),
                    branch
                );
            }
            app.insert_resource(PendingEffects(vec![Effect::SaveVariable {
                actor: String::new(),
                name: "stock".into(),
                clear: false,
            }]));
            app.add_systems(Update, world::apply_saved_data);
            app.update();
        }
        assert_eq!(
            save::read(&author).unwrap().globals["stock"],
            Evaluated::Number(4.)
        );
        assert_eq!(
            save::read(&variant).unwrap().globals["stock"],
            Evaluated::Number(10.)
        );
    });
}

fn effect(app: &mut App, effect: Effect) {
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(effect);
    app.update();
}

#[test]
fn fresh_restart() {
    isolated("fresh_restart", || {
        let mut project = Project::starter("Harvest", Mode::TwoD);
        project.actors = vec![Actor::blank("Cart", Mode::TwoD)];
        project.living = serde_json::from_value(serde_json::json!({
            "enabled": true, "saves": "asked",
            "clock": {"tick_millis": 250, "away": false},
            "resources": [{"id": "grain"}],
            "regions": [{"id": "farm", "stock": {"grain": 7}}],
            "rules": [{"id":"harvest", "regions":["farm"],
                "trigger":{"on":"every", "ticks":1}, "quiet":true,
                "steps":[{"do":"make", "resource":"grain", "amount":"2"}]}]
        }))
        .unwrap();
        let open = || {
            let mut engine = loaded(&project);
            world::load_saved_data(&mut engine);
            let mut app = simulation::headless(engine, Mode::TwoD, true);
            app.update();
            app
        };
        let ask = |app: &mut App, verb: &str| {
            effect(
                app,
                Effect::Verb {
                    actor: project.actors[0].id.clone(),
                    verb: verb.into(),
                    args: vec![],
                },
            )
        };
        let summary = |app: &App| {
            let living = app.world().resource::<living::Living>();
            let world = living::lock(living.world().expect("running living world"));
            (world.tick(), world.stock(Holder::Region(0), 0))
        };
        let mut app = open();
        for _ in 0..60 {
            app.update();
        }
        let original = summary(&app);
        assert_eq!(original.0, 4);
        assert!(original.1 > 7);
        ask(&mut app, "living_save");
        drop(app);
        let mut app = open();
        ask(&mut app, "living_restart");
        assert_eq!(summary(&app), (0, 7));
        drop(app);
        // Asked saves keep the old world until the new world is explicitly saved.
        let mut app = open();
        app.update();
        assert_eq!(summary(&app), original);
        ask(&mut app, "living_restart");
        for _ in 0..30 {
            app.update();
        }
        let replacement = summary(&app);
        assert_eq!(replacement.0, 2);
        ask(&mut app, "living_save");
        drop(app);
        let mut app = open();
        app.update();
        assert_eq!(summary(&app), replacement);
        let aside = save::path(&project.id).with_extension("living.aside-1");
        let (_, old) = Store::open(&aside, &Providers::default()).unwrap();
        let old = old.unwrap().world;
        assert_eq!((old.tick(), old.stock(Holder::Region(0), 0)), original);
    });
}

#[test]
fn carried_reentry() {
    isolated("carried_reentry", || {
        let mut project = Project::starter("Road", Mode::TwoD);
        let home = project.active_scene.clone();
        project.scenes[0].name = "Depot".into();
        let mut cart = Actor::blank("Cart", Mode::TwoD);
        cart.components.insert(ActorComponent::Persist);
        cart.graph.create_variable("load").unwrap();
        let id = cart.id.clone();
        project.actors = vec![cart];
        project.add_scene("Market", Some(Mode::ThreeD));
        project.active_scene = home;
        let mut app = simulation::headless(loaded(&project), Mode::TwoD, true);
        for _ in 0..5 {
            app.update();
        }
        for load in [1., 2.] {
            app.world()
                .non_send::<Engine>()
                .variables
                .write(&id, "load", Evaluated::Number(load));
            let x = load as f32 * 200.;
            effect(
                &mut app,
                Effect::GoTo {
                    actor: id.clone(),
                    position: [x, 0., 0.],
                },
            );
            for (scene, expected_x) in [("Market", x / 100.), ("Depot", x)] {
                let mut errors = Vec::new();
                world::request_scene_switch(
                    &mut app.world_mut().non_send_mut::<Engine>(),
                    &id,
                    scene,
                    "none",
                    &mut errors,
                );
                assert!(errors.is_empty());
                for _ in 0..8 {
                    app.update();
                }
                let w = app.world_mut();
                let raw: Vec<_> = w
                    .query::<(Entity, &ActorId)>()
                    .iter(w)
                    .filter_map(|(e, actor)| (actor.0 == id).then_some(e))
                    .collect();
                let engine = w.non_send::<Engine>();
                assert_eq!(engine.project.active_scene().name, scene);
                assert_eq!(raw, [engine.entities[&id]]);
                assert_eq!(
                    w.get::<Transform>(raw[0]).unwrap().translation.x,
                    expected_x
                );
                assert_eq!(engine.variables.read(&id, "load"), Evaluated::Number(load));
            }
        }
    });
}
