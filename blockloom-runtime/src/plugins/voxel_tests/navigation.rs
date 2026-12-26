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
