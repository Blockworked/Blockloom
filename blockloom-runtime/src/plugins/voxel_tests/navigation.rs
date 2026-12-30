use super::*;
use crate::engine::PendingEffects;
use crate::engine::PhysicsPose;
use crate::simulation::SimStep;
use blockloom_core::vm::Effect;

fn bridge(streamed: bool) -> (App, String, Entity) {
    let mut project = Project::starter("Bridge", Mode::ThreeD);
    project.active_scene_mut().actors.clear();
    let id = project.add_actor(Actor::new(
        "Walker",
        Visual::Cuboid {
            size: [0.6, 1., 0.6],
            color: "#ffffff".into(),
        },
    ));
    let actor = project.actor_mut(&id).unwrap();
    actor.components.placement_mut().position = [-1.5, 1.5, 4.5];
    actor.components.insert(ActorComponent::Plugin {
        record: PluginRecord::new(ID, "viewer", 1, json!({})),
    });
    project.active_scene_mut().world.fixed_rate = 60.;
    project.set_plugin_resource(PluginRecord::new(
        ID,
        "world",
        1,
        json!({"preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],
            "solid":true,"streamed":streamed,"stream_radius":1,"pages_per_tick":2,
            "lighting":false,"distant_chunks":0,"edits":["fill -6 0 4 6 0 4 stone"]}),
    ));
    let mut app = linked_world(project);
    app.add_systems(FixedUpdate, issue.in_set(SimStep::Scripts));
    for _ in 0..12 {
        app.update();
    }
    let entity = app.world().non_send::<Engine>().entities[&id];
    (app, id, entity)
}

#[derive(Resource)]
struct WalkTo(String);

fn issue(walker: Option<Res<WalkTo>>, mut effects: ResMut<PendingEffects>) {
    if let Some(walker) = walker {
        effects.0.push(Effect::NavigateTo {
            actor: walker.0.clone(),
            target: [5.5, 1.5, 4.5],
            speed: 120.,
        });
    }
}

fn advance(app: &mut App, actor: &str, entity: Entity) -> Vec3 {
    app.insert_resource(WalkTo(actor.into()));
    app.update();
    app.world_mut().remove_resource::<WalkTo>();
    app.world()
        .get::<PhysicsPose>(entity)
        .unwrap()
        .0
        .translation
}

#[test]
fn a_cut_bridge_stops_navigation_until_the_restored_floor_is_installed() {
    for streamed in [true, false] {
        let (mut app, actor, entity) = bridge(streamed);
        let lip = Vec3::new(-0.5, 1.5, 4.5);
        assert_eq!(advance(&mut app, &actor, entity), lip);
        act_for_test_scoped(
            &mut app,
            ID,
            "edit_batch",
            json!({"ops":[{"op":"remove","cell":[0,0,4]}]}),
        );
        assert_eq!(
            query(&app, "last_edit", json!({}))["receipt"]["status"],
            "accepted"
        );
        for _ in 0..6 {
            assert_eq!(
                advance(&mut app, &actor, entity),
                lip,
                "crossed a cut bridge"
            );
        }
        act_for_test_scoped(&mut app, ID, "edit_history", json!({"direction":"undo"}));
        assert_eq!(status(&app, 0, 4)["ready"], false);
        assert_eq!(
            advance(&mut app, &actor, entity),
            lip,
            "beat the new collider"
        );
        for _ in 0..6 {
            app.update();
        }
        assert_eq!(status(&app, 0, 4)["ready"], true);
        for x in 0..6 {
            assert_eq!(
                advance(&mut app, &actor, entity),
                Vec3::new(x as f32 + 0.5, 1.5, 4.5)
            );
        }
    }
}

#[test]
fn changed_regions_wait_for_the_latest_collision_without_rebaking_actor_navigation() {
    for streamed in [true, false] {
        let (mut app, _, _) = bridge(streamed);
        let nav = |app: &App| {
            app.world()
                .get_resource_ref::<crate::world::NavMesh>()
                .unwrap()
                .last_changed()
        };
        let before = nav(&app);
        let changes = |app: &App, after: u64| query(app, "regions", json!({"after":after}));
        assert_eq!(changes(&app, 0)["sequence"], 0);
        let remove =
            json!({"ops":[{"op":"remove","cell":[-1,0,4]},{"op":"remove","cell":[0,0,4]}]});
        for (op, args) in [
            ("edit_batch", remove),
            ("edit_history", json!({"direction":"undo"})),
            ("edit_history", json!({"direction":"redo"})),
        ] {
            act_for_test_scoped(&mut app, ID, op, args);
            assert!(!app.world().non_send::<Engine>().plugins.nav_dirty.get());
            let pending = changes(&app, 0);
            assert_eq!(pending["sequence"], 0, "{pending}");
            assert_eq!(pending["pending"], 2, "{pending}");
        }
        let receipt = query(&app, "last_edit", json!({}))["receipt"].clone();
        for _ in 0..8 {
            app.update();
            for batch in changes(&app, 0)["batches"].as_array().unwrap() {
                for region in batch["regions"].as_array().unwrap() {
                    let x = region["tile"][0].as_i64().unwrap() as i32;
                    let state = status(&app, x, 4);
                    assert_eq!(state["ready"], true, "{state}");
                    assert!(region["installed"]["fixed_tick"].as_u64().unwrap() > 0);
                    assert_eq!(
                        region["installed"]["shape_revision"],
                        state["collision"]["installed"]
                    );
                    assert_eq!(region["revision"], receipt["revision"]);
                    assert_eq!(region["bounds"], json!([[x, 0, 4], [x, 0, 4]]));
                }
            }
        }
        let result = changes(&app, 0);
        assert_eq!(result["pending"], 0, "{result}");
        let mut xs = result["batches"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|b| b["regions"].as_array().unwrap())
            .map(|r| r["tile"][0].as_i64().unwrap())
            .collect::<Vec<_>>();
        xs.sort();
        assert_eq!(xs, [-1, 0]);
        assert_eq!(nav(&app), before);
        let seq = result["sequence"].as_u64().unwrap();
        assert_eq!(changes(&app, seq)["batches"], json!([]));
        act_for_test_scoped(&mut app, ID, "edit_history", json!({"direction":"undo"}));
        for _ in 0..8 {
            app.update();
        }
        assert!(changes(&app, seq)["sequence"].as_u64().unwrap() > seq);
        assert_eq!(nav(&app), before);
    }
}

/// A character that finds its own way, on ground made of blocks.
fn finder(position: [f32; 3], settings: Value, marks: Vec<Actor>) -> (App, String, Entity) {
    let mut project = Project::starter("Voxel ways", Mode::ThreeD);
    project.active_scene_mut().actors.clear();
    let mut actor = Actor::blank("Walker", Mode::ThreeD);
    actor.id = "walker".into();
    actor.components.placement_mut().position = position;
    actor.components.insert(ActorComponent::Plugin {
        record: PluginRecord::new(ID, "viewer", 1, json!({})),
    });
    actor
        .components
        .insert(ActorComponent::CharacterController {
            controller: CharacterControllerSpec {
                radius: 0.35,
                height: 1.8,
                ..Default::default()
            },
        });
    actor.components.insert(ActorComponent::CharacterMotor {
        motor: CharacterMotorSpec {
            owner: MotorOwner::Ai,
            ..CharacterMotorSpec::for_mode(Mode::ThreeD)
        },
    });
    actor.components.insert(ActorComponent::Pathfinder {
        pathfinder: Default::default(),
    });
    let id = project.add_actor(actor);
    for mark in marks {
        project.add_actor(mark);
    }
    project.active_scene_mut().world.fixed_rate = 60.;
    project.set_plugin_resource(PluginRecord::new(ID, "world", 1, settings));
    let mut app = linked_world(project);
    app.init_resource::<Send>()
        .add_systems(FixedUpdate, send.in_set(SimStep::Scripts));
    for _ in 0..60 {
        app.update();
    }
    let entity = app.world().non_send::<Engine>().entities[&id];
    (app, id, entity)
}

#[derive(Resource, Default)]
struct Send(Option<[f32; 3]>);

fn send(to: Res<Send>, mut effects: ResMut<PendingEffects>) {
    if let Some(target) = to.0 {
        effects.0.push(Effect::NavigateTo {
            actor: "walker".into(),
            target,
            speed: 4.,
        });
    }
}

fn way() -> blockloom_core::nav::agent::Progress {
    blockloom_core::sense::read(|s| s.npcs.routes.get("walker").map(|r| r.state))
        .unwrap_or_default()
}

fn stands(app: &App, entity: Entity) -> Vec3 {
    app.world()
        .get::<PhysicsPose>(entity)
        .unwrap()
        .0
        .translation
        - Vec3::Y * 0.98
}

/// Runs until `done`, never letting it fall.
fn run_until(app: &mut App, entity: Entity, most: usize, done: impl Fn(&App) -> bool) -> bool {
    for _ in 0..most {
        app.update();
        let feet = stands(app, entity);
        assert!(feet.y > 0.6, "fell to {feet} while {}", way().name());
        if done(app) {
            return true;
        }
    }
    false
}

#[test]
fn a_pathfinder_crosses_a_voxel_bridge_only_while_it_is_there() {
    use blockloom_core::nav::agent::Progress;
    for streamed in [true, false] {
        let (mut app, _, entity) = finder(
            [-6.5, 2.2, 4.5],
            json!({"preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],
                "solid":true,"streamed":streamed,"stream_radius":2,"pages_per_tick":8,
                "lighting":false,"distant_chunks":0,"ticks":false,
                "edits":["fill -12 0 0 -4 0 9 stone","fill 4 0 0 12 0 9 stone",
                    "fill -3 0 4 3 0 5 stone"]}),
            vec![],
        );
        let cut = |app: &mut App, material: &str| {
            act_for_test_scoped(
                app,
                ID,
                "fill",
                json!({"x1":-1,"y1":0,"z1":4,"x2":1,"y2":0,"z2":5,"material":material}),
            );
        };
        app.world_mut().resource_mut::<Send>().0 = Some([8.5, 1.5, 4.5]);
        assert!(run_until(&mut app, entity, 200, |app| {
            stands(app, entity).x > -5.
        }));
        cut(&mut app, "air");
        run_until(&mut app, entity, 200, |app| {
            assert!(stands(app, entity).x < -0.6, "over the cut");
            false
        });
        // A streamed world can't say there is no way, only that none is loaded.
        assert!(
            matches!(way(), Progress::NoWay | Progress::Unknown),
            "{}",
            way().name()
        );
        cut(&mut app, "stone");
        assert!(
            run_until(&mut app, entity, 600, |_| way() == Progress::Arrived),
            "{} at {}",
            way().name(),
            stands(&app, entity)
        );
    }
}

#[test]
fn a_pathfinder_takes_a_tunnel_once_it_is_dug_high_enough() {
    use blockloom_core::nav::agent::Progress;
    let (mut app, _, entity) = finder(
        [-6.5, 2.2, 4.5],
        json!({"preset":"empty","min_cell":[-32,0,0],"size":[64,16,16],
            "solid":true,"streamed":false,"lighting":false,"distant_chunks":0,"ticks":false,
            "edits":["fill -12 0 0 12 0 9 stone","fill -2 1 0 2 5 9 stone"]}),
        vec![],
    );
    app.world_mut().resource_mut::<Send>().0 = Some([8.5, 1.5, 4.5]);
    assert!(run_until(&mut app, entity, 300, |_| way() == Progress::NoWay));
    let dig = |app: &mut App, top: i32| {
        act_for_test_scoped(
            app,
            ID,
            "fill",
            json!({"x1":-2,"y1":1,"z1":4,"x2":2,"y2":top,"z2":4,"material":"air"}),
        );
    };
    dig(&mut app, 1);
    assert!(!run_until(&mut app, entity, 120, |_| way()
        != Progress::NoWay
        && way() != Progress::Planning));
    dig(&mut app, 2);
    assert!(
        run_until(&mut app, entity, 600, |_| way() == Progress::Arrived),
        "{} at {}",
        way().name(),
        stands(&app, entity)
    );
}

#[test]
fn a_pathfinder_rides_a_ferry_built_of_blocks() {
    use blockloom_core::nav::agent::{DeckStopSpec, Progress};
    const FERRY: &str = "plugin:com.blockworked.voxel/assembly/1";
    let stop = |id: &str, at: [f32; 3]| {
        let mut actor = Actor::blank(id, Mode::ThreeD);
        actor.id = id.into();
        actor.components.placement_mut().position = at;
        actor.components.insert(ActorComponent::DeckStop {
            deck_stop: DeckStopSpec {
                deck: FERRY.into(),
                closed: false,
            },
        });
        actor
    };
    let (mut app, _, entity) = finder(
        [-9.5, 2.2, 7.5],
        json!({"preset":"empty","min_cell":[-32,0,0],"size":[64,16,16],
            "solid":true,"streamed":false,"lighting":false,"distant_chunks":0,"ticks":false,
            "edits":["fill -14 0 0 -5 0 9 stone","fill 5 0 0 14 0 9 stone",
                "fill -4 0 3 -2 0 5 stone"]}),
        vec![
            stop("west", [-5.5, 1.1, 4.5]),
            stop("east", [6.5, 1.1, 4.5]),
        ],
    );
    act_for_test_scoped(
        &mut app,
        ID,
        "assemble",
        json!({"x1":-4,"y1":0,"z1":3,"x2":-2,"y2":0,"z2":5,"label":"ferry"}),
    );
    for _ in 0..20 {
        app.update();
    }
    app.world_mut().resource_mut::<Send>().0 = Some([10.5, 1.5, 2.5]);
    assert!(
        run_until(&mut app, entity, 600, |_| way() == Progress::Riding),
        "{} at {}",
        way().name(),
        stands(&app, entity)
    );
    act_for_test_scoped(
        &mut app,
        ID,
        "assembly_trip",
        json!({"id":1,"dx":6,"dy":0,"dz":0,"turn":0,"seconds":3,"return_home":false}),
    );
    assert!(
        run_until(&mut app, entity, 900, |_| way() == Progress::Arrived),
        "{} at {}",
        way().name(),
        stands(&app, entity)
    );
}
