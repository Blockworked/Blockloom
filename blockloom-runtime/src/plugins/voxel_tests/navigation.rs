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
