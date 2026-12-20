use super::*;
use crate::doorways::DoorProxy;
use crate::engine::{PhysicsPose, PrevPose};
use crate::queries::d2::World2;
use bevy::ecs::system::RunSystemOnce;
use bevy_rapier2d::prelude as rp;
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::query::{
    QueryFilter, QueryOutcome, QueryRequest, QueryService, QueryShape,
};
use blockloom_core::physics::{ColliderShape, ColliderSpec, ContactPhase, RigidbodySpec};
use blockloom_core::scene::{BodyKind, Physics};
use blockloom_core::tilemap::{RoomDoorway, RoomEdge, RoomSpec};

fn rect(id: &str, xy: [f32; 2], size: [f32; 2], kind: BodyKind) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Rect {
            size,
            color: "#ffffff".into(),
        },
    );
    actor.id = id.into();
    actor.components.placement_mut().position = [xy[0], xy[1], 0.];
    if kind != BodyKind::None {
        actor.components.set_physics(Physics {
            body: kind,
            friction: 0.,
            restitution: 0.,
            ..default()
        });
    }
    actor
}

// (0, 0) facing right meets (1000, 0) facing down.
fn rooms() -> Project {
    let mut project = Project::starter("Doorways", Mode::TwoD);
    project.world.gravity = [0.; 3];
    project.actors.clear();
    for (id, xy, to) in [("hall", [-200., 0.], "shaft"), ("shaft", [1000., 200.], "")] {
        let mut room = rect(id, xy, [1.; 2], BodyKind::None);
        room.components.insert(ActorComponent::Room {
            room: RoomSpec {
                size: [400.; 2],
                doorway: RoomDoorway {
                    to: to.into(),
                    to_edge: RoomEdge::Bottom,
                    width: 100.,
                    ..default()
                },
                ..default()
            },
        });
        project.add_actor(room);
    }
    project
}

fn run(project: Project) -> App {
    let mut app = headless_built(project, Mode::TwoD, None);
    app.update();
    app
}

fn entity(app: &App, id: &str) -> Entity {
    app.world().non_send::<Engine>().entities[id]
}

fn proxies(app: &mut App) -> Vec<Entity> {
    app.world_mut()
        .query_filtered::<Entity, With<DoorProxy>>()
        .iter(app.world())
        .collect()
}

fn velocity(app: &mut App, id: &str, v: Vec2) {
    let e = entity(app, id);
    app.world_mut().get_mut::<rp::Velocity>(e).unwrap().linear = v;
}

fn xy(app: &App, e: Entity) -> Vec2 {
    app.world()
        .get::<Transform>(e)
        .unwrap()
        .translation
        .truncate()
}

#[test]
fn kinematic_copy_follows_the_source_and_retires_when_disabled() {
    let mut p = rooms();
    p.add_actor(rect("push", [990., 30.], [8., 20.], BodyKind::Kinematic));
    p.add_actor(rect("far", [1000., 300.], [10.; 2], BodyKind::Static));
    p.add_actor(rect("crate", [-2., 0.], [10.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    let copies = proxies(&mut app);
    assert_eq!(copies.len(), 1);
    let copy = copies[0];
    let source = entity(&app, "push");
    assert_eq!(app.world().get::<DoorProxy>(copy).unwrap().source, source);
    assert_eq!(
        app.world().get::<rp::RigidBody>(copy),
        Some(&rp::RigidBody::KinematicPositionBased)
    );
    assert!(xy(&app, copy).distance(Vec2::new(30., 10.)) < 0.001);
    let turn = app.world().get::<Transform>(copy).unwrap().rotation;
    assert!((turn * Vec3::Y).distance(Vec3::X) < 0.001);
    app.world_mut()
        .get_mut::<PhysicsPose>(source)
        .unwrap()
        .0
        .translation
        .y = 20.;
    app.update();
    assert!(xy(&app, copy).distance(Vec2::new(20., 10.)) < 0.001);
    app.world_mut()
        .entity_mut(source)
        .insert(rp::ColliderDisabled);
    app.update();
    assert!(proxies(&mut app).is_empty());
}

#[test]
fn a_planned_floor_keeps_one_contact_across_the_handover() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::None));
    p.add_actor(rect("floor", [1015., 40.], [10., 80.], BodyKind::None));
    let library = p.physics.materials.clone();
    let scene = p.active_scene_mut();
    scene
        .set_rigidbody("crate", RigidbodySpec::default(), &library)
        .unwrap();
    let shape = |size| ColliderSpec::new(ColliderShape::Rect { size });
    scene
        .add_collider("crate", shape([20.; 2]), &library)
        .unwrap();
    let floor = scene
        .add_collider("floor", shape([10., 80.]), &library)
        .unwrap();
    let mut app = run(p);
    velocity(&mut app, "crate", Vec2::new(120., 0.));
    let mut phases = Vec::new();
    for _ in 0..7 {
        app.update();
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        assert_eq!(engine.contacts.pairs_between("crate", "floor"), 1);
        for event in engine.contacts.deliver(u64::MAX) {
            assert!(event.a.collider == floor || event.b.collider == floor);
            assert!(!event.payload.unwrap().points.is_empty());
            phases.push(event.phase);
        }
    }
    assert!(xy(&app, entity(&app, "crate")).x > 990.);
    assert_eq!(phases[0], ContactPhase::Enter);
    assert!(
        phases[1..].iter().all(|phase| *phase == ContactPhase::Stay),
        "{phases:?}"
    );
}

#[test]
fn first_step_clips_scenery_behind_the_wall_but_keeps_the_remote_face() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    p.add_actor(rect("junk", [8., 0.], [8., 50.], BodyKind::Static));
    p.add_actor(rect("wall", [1000., 11.], [50., 10.], BodyKind::Static));
    p.add_actor(rect("outside", [9., 20.], [10.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    let engine = app.world().non_send::<Engine>();
    assert!(!engine.contacts.is_touching("crate", "junk"));
    assert!(engine.contacts.is_touching("crate", "wall"));
    assert!(!engine.contacts.is_touching("outside", "wall"));
    assert!((xy(&app, entity(&app, "crate")).x + 4.).abs() < 0.01);
}

#[test]
fn centre_crosses_both_ways_with_overshoot_and_world_gravity() {
    let mut p = rooms();
    p.world.gravity = [0., -600., 0.];
    for (id, y) in [("crate", 0.), ("beside", 80.)] {
        p.add_actor(rect(id, [-3., y], [20.; 2], BodyKind::Dynamic));
    }
    let mut app = run(p);
    let body = entity(&app, "crate");
    velocity(&mut app, "crate", Vec2::new(120., 0.));
    velocity(&mut app, "beside", Vec2::new(360., 0.));
    app.update();
    assert!((xy(&app, body).x + 1.).abs() < 0.01);
    assert!((xy(&app, entity(&app, "beside")).x - 3.).abs() < 0.01);
    app.update();
    let pos = xy(&app, body);
    assert!((pos.y - 1.).abs() < 0.01 && pos.x > 1000., "{pos:?}");
    assert_eq!(
        app.world()
            .get::<PrevPose>(body)
            .unwrap()
            .0
            .translation
            .truncate(),
        pos
    );
    let at_exit = QueryRequest::Overlap {
        shape: QueryShape::Ball { radius: 1. },
        at: pos.extend(0.).to_array(),
    };
    assert_eq!(ask(&mut app, at_exit, default()).hits[0].actor, "crate");
    let v = |app: &App| app.world().get::<rp::Velocity>(body).unwrap().linear;
    assert!(
        v(&app).distance(Vec2::new(20., 120.)) < 0.01,
        "{:?}",
        v(&app)
    );
    app.update();
    assert!(v(&app).distance(Vec2::new(20., 110.)) < 0.01);
    velocity(&mut app, "crate", Vec2::new(0., -600.));
    app.update();
    assert!(xy(&app, body).x < 0. && v(&app).x < -600.);
}

fn ask(app: &mut App, request: QueryRequest, filter: QueryFilter) -> QueryOutcome {
    app.world_mut()
        .run_system_once(move |world: World2| world.service().run(&request, &filter, 8))
        .unwrap()
}

#[test]
fn queries_skip_copies_and_rays_continue_in_the_destination_frame() {
    let mut p = rooms();
    p.add_actor(rect("near", [-50., 0.], [10.; 2], BodyKind::Static));
    p.add_actor(rect("wall", [1000., 30.], [20., 10.], BodyKind::Static));
    p.add_actor(rect("junk", [10., 0.], [10.; 2], BodyKind::Static));
    let mut app = run(p);
    app.update();
    assert!(!proxies(&mut app).is_empty());
    for request in [
        QueryRequest::Overlap {
            shape: QueryShape::Ball { radius: 1. },
            at: [30., 0., 0.],
        },
        QueryRequest::Closest {
            point: [30., 0., 0.],
            max_distance: 2.,
        },
        QueryRequest::Cast {
            shape: QueryShape::Ball { radius: 1. },
            from: [20., 0., 0.],
            to: [40., 0., 0.],
        },
    ] {
        assert!(ask(&mut app, request, default()).hits.is_empty());
    }
    let ray = |all| QueryRequest::Ray {
        from: [-100., 0., 0.],
        to: [100., 0., 0.],
        all,
    };
    let hits = ask(&mut app, ray(true), default()).hits;
    assert_eq!(
        hits.iter().map(|h| h.actor.as_str()).collect::<Vec<_>>(),
        ["near", "wall"]
    );
    assert_eq!(ask(&mut app, ray(false), default()).hits[0].actor, "near");
    let wall = &ask(&mut app, ray(false), QueryFilter::as_actor("near")).hits[0];
    assert_eq!(wall.actor, "wall");
    assert!((wall.distance - 125.).abs() < 0.001 && (wall.fraction - 0.625).abs() < 0.001);
    assert!((wall.point[0] - 1000.).abs() < 0.001 && (wall.point[1] - 25.).abs() < 0.001);
    assert!(wall.normal[1] < -0.99 && !wall.started_inside);
}

#[test]
fn rays_from_either_side_hit_the_near_face_of_one_straddling_crate() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    for (from, to, distance) in [
        ([-100., 0., 0.], [100., 0., 0.], 86.),
        ([1000., 100., 0.], [1000., -100., 0.], 94.),
        ([1000., 100., 0.], [1000., 2., 0.], 94.),
    ] {
        for all in [false, true] {
            let ray = QueryRequest::Ray { from, to, all };
            let hits = ask(&mut app, ray.clone(), default()).hits;
            assert_eq!(hits.len(), 1, "{hits:?}");
            assert_eq!(hits[0].actor, "crate");
            assert!((hits[0].distance - distance).abs() < 0.001, "{hits:?}");
            assert!(
                ask(&mut app, ray, QueryFilter::as_actor("crate"))
                    .hits
                    .is_empty()
            );
        }
    }
}

#[test]
fn a_kinematic_controller_crosses_without_sweeping_against_solver_copies() {
    let mut p = rooms();
    p.add_actor(rect("walker", [-30., 0.], [10.; 2], BodyKind::Kinematic));
    p.add_actor(rect("wall", [1000., 15.], [40., 10.], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let walker = entity(&app, "walker");
    app.world_mut()
        .entity_mut(walker)
        .insert(rp::KinematicCharacterController {
            translation: Some(Vec2::new(60., 0.)),
            ..default()
        });
    app.update();
    let at = xy(&app, walker);
    assert!(at.distance(Vec2::new(1000., 30.)) < 0.01, "{at:?}");
    app.update();
    assert!(xy(&app, walker).distance(at) < 0.01);
}
