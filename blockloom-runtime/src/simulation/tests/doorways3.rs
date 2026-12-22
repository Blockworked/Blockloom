use super::*;
use crate::doorways::DoorProxy;
use crate::engine::{PhysicsPose, PrevPose};
use crate::queries::d3::World3;
use bevy::ecs::system::RunSystemOnce;
use bevy_rapier3d::prelude as rp;
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::ContactPhase;
use blockloom_core::physics::query::{
    QueryFilter, QueryOutcome, QueryRequest, QueryService, QueryShape,
};
use blockloom_core::scene::{BodyKind, Physics};
use blockloom_core::tilemap::{RoomDoorway3, RoomFace, RoomSpec};

fn cuboid(id: &str, at: [f32; 3], size: [f32; 3], kind: BodyKind) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Cuboid {
            size,
            color: "#ffffff".into(),
        },
    );
    actor.id = id.into();
    actor.components.placement_mut().position = at;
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

// Hall +X meets the vault's -Z wall or its floor.
fn rooms(to_face: RoomFace) -> Project {
    let mut p = Project::starter("Doorways 3D", Mode::ThreeD);
    p.world.gravity = [0.; 3];
    p.actors.clear();
    let vault = if to_face == RoomFace::Back {
        [20., 0., 4.]
    } else {
        [20., 4., 0.]
    };
    for (id, at, to) in [("hall", [-4., 0., 0.], "vault"), ("vault", vault, "")] {
        let mut room = cuboid(id, at, [1.; 3], BodyKind::None);
        room.components.insert(ActorComponent::Room {
            room: RoomSpec {
                size: [8.; 2],
                depth: 8.,
                doorway_3d: RoomDoorway3 {
                    to: to.into(),
                    to_face,
                    size: [2., 3.],
                    ..default()
                },
                ..default()
            },
        });
        crate::contacts::listen_for_stays(&mut room);
        p.add_actor(room);
    }
    p
}

fn run(p: Project) -> App {
    let mut app = headless_built(p, Mode::ThreeD, None);
    app.update();
    app
}

fn id(app: &App, actor: &str) -> Entity {
    app.world().non_send::<Engine>().entities[actor]
}

fn pos(app: &App, actor: &str) -> Vec3 {
    app.world()
        .get::<PhysicsPose>(id(app, actor))
        .unwrap()
        .0
        .translation
}

fn ask(app: &mut App, request: QueryRequest, filter: QueryFilter) -> QueryOutcome {
    app.world_mut()
        .run_system_once(move |world: World3| world.service().run(&request, &filter, 8))
        .unwrap()
}

#[test]
fn floor_crossing_maps_spin_preserves_overshoot_and_resumes_world_gravity() {
    let mut p = rooms(RoomFace::Bottom);
    p.world.gravity = [0., -6., 0.];
    for (name, y, z) in [("cube", 0., 0.), ("wide", 0., 2.), ("high", 2., 0.)] {
        p.add_actor(cuboid(name, [-0.1, y, z], [0.25; 3], BodyKind::Dynamic));
    }
    let mut app = run(p);
    let cube = id(&app, "cube");
    for name in ["cube", "wide", "high"] {
        let entity = id(&app, name);
        let mut v = app.world_mut().get_mut::<rp::Velocity>(entity).unwrap();
        v.linear = Vec3::X * 12.;
        v.angular = Vec3::X * 2.;
    }
    app.update();
    let at = pos(&app, "cube");
    assert!(
        (at.y - 0.1).abs() < 0.001 && (at.x - 20.).abs() < 0.001,
        "{at:?}"
    );
    assert_eq!(app.world().get::<PrevPose>(cube).unwrap().0.translation, at);
    let pose = app.world().get::<PhysicsPose>(cube).unwrap().0;
    assert!((pose.rotation * Vec3::X).distance(Vec3::Y) < 0.001);
    for name in ["wide", "high"] {
        assert!((pos(&app, name).x - 0.1).abs() < 0.001);
    }
    let v = app.world().get::<rp::Velocity>(cube).unwrap();
    assert!(v.angular.distance(2. * Vec3::Y) < 0.001, "{v:?}");
    assert!(v.linear.distance(Vec3::new(0., 12., 0.1)) < 0.001, "{v:?}");
    let hit = ask(
        &mut app,
        QueryRequest::Overlap {
            shape: QueryShape::Ball { radius: 0.02 },
            at: at.to_array(),
        },
        default(),
    );
    assert_eq!(hit.hits[0].actor, "cube");
    app.update();
    let v = app.world().get::<rp::Velocity>(cube).unwrap();
    assert!(v.linear.distance(Vec3::new(0., 11.9, 0.1)) < 0.001, "{v:?}");
    app.world_mut()
        .get_mut::<rp::Velocity>(cube)
        .unwrap()
        .linear = -Vec3::Y * 24.;
    app.update();
    assert!(pos(&app, "cube").x < 0.);
    assert!(app.world().get::<rp::Velocity>(cube).unwrap().linear.x < -24.);
}

#[test]
fn proxy_tracks_kinematic_source_then_retires() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid(
        "pusher",
        [20., 0., 1.],
        [0.5; 3],
        BodyKind::Kinematic,
    ));
    let mut app = run(p);
    app.update();
    let source = id(&app, "pusher");
    let mut query = app
        .world_mut()
        .query::<(Entity, &DoorProxy, &rp::RigidBody, &Transform)>();
    let (proxy, key, kind, pose) = query.single(app.world()).unwrap();
    assert_eq!(key.source, source);
    assert_eq!(*kind, rp::RigidBody::KinematicPositionBased);
    assert_eq!(pose.translation, Vec3::X);
    assert!((pose.rotation * Vec3::Z).distance(Vec3::X) < 0.001);
    app.world_mut()
        .get_mut::<PhysicsPose>(source)
        .unwrap()
        .0
        .translation
        .z = 0.75;
    app.update();
    assert_eq!(
        app.world().get::<Transform>(proxy).unwrap().translation.x,
        0.75
    );
    app.world_mut()
        .entity_mut(source)
        .insert(rp::ColliderDisabled);
    app.update();
    assert!(query.iter(app.world()).next().is_none());
}

#[test]
fn first_step_clips_local_wall_and_reports_remote_contact_in_both_frames() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("cube", [-0.1, 0., 0.], [1.; 3], BodyKind::Dynamic));
    p.add_actor(cuboid(
        "hidden",
        [0.25, 0., 0.],
        [0.2, 2., 2.],
        BodyKind::Static,
    ));
    p.add_actor(cuboid(
        "stop",
        [20., 0., 0.5],
        [2., 2., 0.2],
        BodyKind::Static,
    ));
    let mut app = run(p);
    app.update();
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    assert!(!engine.contacts.is_touching("cube", "hidden"));
    assert!(engine.contacts.is_touching("cube", "stop"));
    let events = engine.contacts.deliver(u64::MAX);
    let event = events
        .iter()
        .find(|e| e.phase == ContactPhase::Enter)
        .unwrap();
    let a = event.seen_by("cube").unwrap().payload.unwrap();
    let b = event.seen_by("stop").unwrap().payload.unwrap();
    assert!(a.normal[0] > 0.99 && b.normal[2] < -0.99, "{a:?} {b:?}");
    assert!((a.points[0].point[0] - 0.4).abs() < 0.005);
    assert!((b.points[0].point[2] - 0.4).abs() < 0.005);
}

#[test]
fn ray_legs_report_total_distance_and_ignore_proxy_and_hidden_wall() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("wall", [20., 0., 2.], [1.; 3], BodyKind::Static));
    p.add_actor(cuboid("hidden", [0.75, 0., 0.], [0.5; 3], BodyKind::Static));
    p.add_actor(cuboid("near", [-1., 0., 0.], [0.5; 3], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let ray = |all| QueryRequest::Ray {
        from: [-2., 0., 0.],
        to: [3., 0., 0.],
        all,
    };
    let hits = ask(&mut app, ray(true), default()).hits;
    assert_eq!(
        hits.iter().map(|h| h.actor.as_str()).collect::<Vec<_>>(),
        ["near", "wall"]
    );
    let h = &ask(&mut app, ray(false), QueryFilter::as_actor("near")).hits[0];
    assert_eq!(h.actor, "wall");
    assert!((h.distance - 3.5).abs() < 0.001 && (h.fraction - 0.7).abs() < 0.001);
    assert_eq!(h.point, [20., 0., 1.5]);
    assert!(h.normal[2] < -0.99 && !h.started_inside);
    let q = QueryRequest::Overlap {
        shape: QueryShape::Ball { radius: 0.05 },
        at: [2., 0., 0.],
    };
    assert!(ask(&mut app, q, default()).hits.is_empty());
}

#[test]
fn vault_ray_hits_the_protruding_face_of_one_hall_cube_once() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("cube", [-0.1, 0., 0.], [1.; 3], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    for all in [true, false] {
        let ray = QueryRequest::Ray {
            from: [20., 0., 2.],
            to: [20., 0., -2.],
            all,
        };
        let hits = ask(&mut app, ray, default()).hits;
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].actor, "cube");
        assert!((hits[0].distance - 1.6).abs() < 0.001 && hits[0].normal[2] > 0.99);
    }
}

#[test]
fn planned_floor_keeps_one_contact_when_the_cube_changes_rooms() {
    use blockloom_core::physics::{ColliderShape, ColliderSpec, RigidbodySpec};
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("cube", [-0.2, 0., 0.], [1.; 3], BodyKind::None));
    p.add_actor(cuboid(
        "floor",
        [20., -0.75, 2.],
        [3., 0.5, 4.],
        BodyKind::None,
    ));
    let library = p.physics.materials.clone();
    let scene = p.active_scene_mut();
    scene
        .set_rigidbody("cube", RigidbodySpec::default(), &library)
        .unwrap();
    let shape = |size| ColliderSpec::new(ColliderShape::Box { size });
    scene
        .add_collider("cube", shape([1.; 3]), &library)
        .unwrap();
    let floor = scene
        .add_collider("floor", shape([3., 0.5, 4.]), &library)
        .unwrap();
    let mut app = run(p);
    let cube = id(&app, "cube");
    app.world_mut()
        .get_mut::<rp::Velocity>(cube)
        .unwrap()
        .linear = Vec3::X * 3.;
    let mut phases = Vec::new();
    for _ in 0..9 {
        app.update();
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        assert_eq!(engine.contacts.pairs_between("cube", "floor"), 1);
        for event in engine.contacts.deliver(u64::MAX) {
            assert!(event.a.collider == floor || event.b.collider == floor);
            assert!(!event.payload.unwrap().points.is_empty());
            phases.push(event.phase);
        }
    }
    assert!(pos(&app, "cube").z > 0.2);
    assert_eq!(phases.len(), 9, "{phases:?}");
    assert_eq!(phases[0], ContactPhase::Enter);
    assert!(
        phases[1..].iter().all(|&phase| phase == ContactPhase::Stay),
        "{phases:?}"
    );
}

#[test]
fn reciprocal_links_share_a_proxy_and_followers_skip_the_gap() {
    let mut p = rooms(RoomFace::Back);
    let vault = &mut p.actors[1];
    let mut room = vault.components.room().unwrap().clone();
    room.doorway_3d = RoomDoorway3 {
        to: "hall".into(),
        face: RoomFace::Back,
        to_face: RoomFace::Right,
        ..default()
    };
    vault.components.insert(ActorComponent::Room { room });
    p.add_actor(cuboid("box", [20., 0., 1.], [0.5; 3], BodyKind::Static));
    p.add_actor(cuboid("cube", [-1., 0., 0.], [0.5; 3], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    assert_eq!(
        app.world_mut()
            .query::<&DoorProxy>()
            .iter(app.world())
            .count(),
        1
    );
    let cube = id(&app, "cube");
    let dest = Vec3::new(20., 0., 0.2);
    app.world_mut()
        .get_mut::<PhysicsPose>(cube)
        .unwrap()
        .0
        .translation = dest;
    app.world_mut()
        .run_system_once(crate::doorways3::follow_crossings)
        .unwrap();
    assert_eq!(
        app.world().get::<PrevPose>(cube).unwrap().0.translation,
        dest
    );
}
