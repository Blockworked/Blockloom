mod cost;
mod joint_motion;
mod multiplayer;
mod oblique;
mod portal_lab;
mod portal_rider;
mod queries;
mod rotation;
mod translation;
mod view;

use super::*;
use crate::doorways::DoorProxy;
use crate::engine::{PhysicsPose, PrevPose};
use crate::queries::d3::World3;
use bevy::ecs::system::RunSystemOnce;
use bevy_rapier3d::prelude as rp;
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::ContactPhase;
use blockloom_core::physics::joints::{self, ConstraintKind, ConstraintSpec};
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
            let cube = event.seen_by("cube").unwrap().payload.unwrap();
            let support = event.seen_by("floor").unwrap().payload.unwrap();
            assert!(cube.normal[1] < -0.99 && support.normal[1] > 0.99);
            assert!((support.points[0].point[0] - 20.).abs() < 0.51);
            if phases.len() < 3 {
                assert!(cube.other_frame_3d.is_some() && cube.points[0].point[0] < 1.);
            } else if phases.len() >= 6 {
                assert!(cube.other_frame_3d.is_none() && cube.points == support.points);
            }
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

fn pair(masses: [f32; 2], bounce: f32) -> Project {
    let mut p = rooms(RoomFace::Back);
    for (name, at, mass) in [
        ("a", [-0.25, 0., 0.], masses[0]),
        ("b", [20., 0., 0.75], masses[1]),
    ] {
        let mut actor = cuboid(name, at, [1.; 3], BodyKind::Dynamic);
        actor.components.set_physics(Physics {
            mass: Some(mass),
            restitution: bounce,
            ..actor.physics()
        });
        p.add_actor(actor);
    }
    p
}

fn launch(app: &mut App, name: &str, v: Vec3) {
    let entity = id(app, name);
    app.world_mut()
        .get_mut::<rp::Velocity>(entity)
        .unwrap()
        .linear = v;
}

fn speed(app: &App, name: &str) -> rp::Velocity {
    *app.world().get::<rp::Velocity>(id(app, name)).unwrap()
}

#[test]
fn unequal_mass_impact_transfers_one_impulse_in_both_frames() {
    for (a, b) in [(6., 0.), (0., -6.), (3., -3.)] {
        let mut app = run(pair([1., 3.], 1.));
        launch(&mut app, "a", a * Vec3::X);
        launch(&mut app, "b", b * Vec3::Z);
        app.update();
        let mean = (a + 3. * b) * 0.25;
        let va = speed(&app, "a");
        let vb = speed(&app, "b");
        assert!(
            va.linear.distance((2. * mean - a) * Vec3::X) < 0.01,
            "{va:?} {vb:?}"
        );
        assert!(
            vb.linear.distance((2. * mean - b) * Vec3::Z) < 0.01,
            "{vb:?}"
        );
        assert!(
            va.angular.length() < 0.01 && vb.angular.length() < 0.01,
            "{va:?} {vb:?}"
        );
        let events = app
            .world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX);
        assert_eq!(events.len(), 1);
        let first = events[0].seen_by("a").unwrap().payload.unwrap();
        let second = events[0].seen_by("b").unwrap().payload.unwrap();
        assert!((first.impulse - 1.5 * (a - b)).abs() < 0.02, "{first:?}");
        assert!(first.normal[0] > 0.999 && second.normal[2] < -0.999);
        assert!((second.points[0].point[2] - 0.25).abs() < 0.001);
    }
}

#[test]
fn a_stack_in_the_vault_loads_a_wall_in_the_hall() {
    load_stack(false);
}

#[test]
fn a_stack_through_two_openings_wakes_when_the_wall_releases() {
    load_stack(true);
}

fn add_loft(p: &mut Project, centre: [f32; 3], depth: f32) {
    let vault = p.actor_mut("vault").unwrap();
    vault.components.placement_mut().position = centre;
    let mut room = vault.components.room().unwrap().clone();
    room.size[1] = 2.;
    room.depth = depth;
    room.doorway_3d = RoomDoorway3 {
        to: "loft".into(),
        face: RoomFace::Top,
        to_face: RoomFace::Bottom,
        ..default()
    };
    vault.components.insert(ActorComponent::Room { room });
    let mut upper = cuboid("loft", [40., 4., 0.], [1.; 3], BodyKind::None);
    upper.components.insert(ActorComponent::Room {
        room: RoomSpec {
            size: [8.; 2],
            depth: 8.,
            ..default()
        },
    });
    p.add_actor(upper);
}

fn load_stack(loft: bool) {
    let mut p = rooms(RoomFace::Bottom);
    p.world.gravity = [0., -9.81, 0.];
    p.add_actor(cuboid(
        "wall",
        [-1.25, 0., 0.],
        [1., 3., 3.],
        BodyKind::Static,
    ));
    p.add_actor(cuboid("base", [-0.25, 0., 0.], [1.; 3], BodyKind::Dynamic));
    if loft {
        add_loft(&mut p, [20., 1., 0.], 8.);
    }
    for i in 0..5 {
        let at = if loft && i >= 2 {
            [40., 0.75 + (i - 2) as f32, 0.]
        } else {
            [20., 0.75 + i as f32, 0.]
        };
        p.add_actor(cuboid(&format!("box{i}"), at, [1.; 3], BodyKind::Dynamic));
    }
    let mut app = run(p);
    let base = id(&app, "base");
    app.world_mut()
        .entity_mut(base)
        .insert((rp::GravityScale(0.), rp::LockedAxes::ROTATION_LOCKED));
    for tick in 0..360 {
        app.update();
        let a = pos(&app, "base");
        let bottom = pos(&app, "box0");
        let top = pos(&app, "box4");
        assert!(
            (a.x + 0.25).abs() < 0.02
                && (bottom.y - 0.75).abs() < 0.02
                && (top.y - if loft { 2.75 } else { 4.75 }).abs() < 0.05,
            "{tick} {a:?} {bottom:?} {top:?}"
        );
        let engine = app.world().non_send::<Engine>();
        assert!(engine.contacts.grounded("box0"), "tick {tick}");
        assert!(!engine.contacts.grounded("base"));
        assert_eq!(engine.contacts.pairs_between("base", "box0"), 1);
        if loft {
            assert!(
                engine.contacts.grounded("box2"),
                "tick {tick} {:?} {:?} {:?} {:?}",
                pos(&app, "box1"),
                pos(&app, "box2"),
                speed(&app, "box1"),
                speed(&app, "box2")
            );
            assert_eq!(engine.contacts.pairs_between("box1", "box2"), 1);
        }
    }
    let wall = id(&app, "wall");
    app.world_mut()
        .entity_mut(wall)
        .insert(rp::ColliderDisabled);
    for _ in 0..12 {
        app.update();
    }
    assert!(speed(&app, "box4").linear.y < -0.5);
    assert!(speed(&app, "base").linear.x < -0.5);
}

fn linked(a: [f32; 3], b: [f32; 3], spec: ConstraintSpec) -> Project {
    use blockloom_core::physics::{ColliderShape, ColliderSpec, RigidbodySpec};
    let mut p = rooms(RoomFace::Back);
    let library = p.physics.materials.clone();
    for (name, at) in [("a", a), ("b", b)] {
        p.add_actor(cuboid(name, at, [0.5; 3], BodyKind::None));
        let scene = p.active_scene_mut();
        scene
            .set_rigidbody(name, RigidbodySpec::default(), &library)
            .unwrap();
        scene
            .add_collider(
                name,
                ColliderSpec::new(ColliderShape::Box { size: [0.5; 3] }),
                &library,
            )
            .unwrap();
    }
    p.active_scene_mut()
        .add_constraint(
            "a",
            ConstraintSpec {
                name: "link".into(),
                target: "b".into(),
                ..spec
            },
            &library,
        )
        .unwrap();
    p
}

fn unfolded(p: Vec3) -> Vec3 {
    if p.x > 10. {
        Vec3::new(p.z, p.y, 20. - p.x)
    } else {
        p
    }
}

#[test]
fn fixed_joint_follows_either_end_across_and_back() {
    for split in [true, false] {
        let (a, b) = if split {
            ([-0.6, 0., 0.], [20., 0., 0.4])
        } else {
            ([-1.6, 0., 0.], [-0.6, 0., 0.])
        };
        let mut app = run(linked(a, b, default()));
        launch(&mut app, "a", 6. * Vec3::X);
        launch(&mut app, "b", 6. * if split { Vec3::Z } else { Vec3::X });
        for tick in 0..48 {
            if tick == 24 {
                for name in ["a", "b"] {
                    launch(&mut app, name, -6. * Vec3::Z);
                }
            }
            app.update();
            let a = unfolded(pos(&app, "a"));
            let b = unfolded(pos(&app, "b"));
            assert!((b - a).distance(Vec3::X) < 0.002, "{tick}: {a:?} {b:?}");
            let state = joints::status("a", "link").unwrap();
            assert!(state.position < 0.002, "{tick}: {state:?}");
            if tick == 23 {
                assert!(pos(&app, "a").x > 19.);
            }
        }
        assert!(pos(&app, "a").x < 0.);
    }
}

#[test]
fn distance_joint_pulls_both_bodies_and_measures_the_unfolded_span() {
    let mut app = run(linked(
        [-0.5, 0., 0.],
        [20., 0., 0.5],
        ConstraintSpec {
            kind: ConstraintKind::Distance,
            auto_configure: false,
            max_distance: 1.,
            ..default()
        },
    ));
    launch(&mut app, "a", -3. * Vec3::X);
    for _ in 0..8 {
        app.update();
        let status = joints::status("a", "link").unwrap();
        let span = unfolded(pos(&app, "b")).distance(pos(&app, "a"));
        assert!(
            (span - 1.).abs() < 0.015 && (status.position - span).abs() < 0.001,
            "{span} {status:?}"
        );
        assert!((speed(&app, "a").linear.x + speed(&app, "b").linear.z + 3.).abs() < 0.001);
    }
    assert!(speed(&app, "b").linear.z < -1.);
}

#[test]
fn a_mapped_slider_keeps_its_limits_after_motor_changes() {
    let mut app = run(linked(
        [-0.8, 0., 0.],
        [20., 0., 0.6],
        ConstraintSpec {
            kind: ConstraintKind::Slider,
            limit: joints::Limit {
                enabled: true,
                min: -0.25,
                max: 0.25,
            },
            ..default()
        },
    ));
    let b = id(&app, "b");
    app.world_mut().entity_mut(b).insert(rp::LockedAxes::all());
    app.update();
    for direction in [1., -1.] {
        joints::run_op("a", "motor speed|link", direction * 1.5).unwrap();
        for _ in 0..55 {
            app.update();
        }
        let status = joints::status("a", "link").unwrap();
        let a = pos(&app, "a");
        assert!(
            (status.position - direction * 0.25).abs() < 0.015
                && (a.x + 0.8 - status.position).abs() < 0.002,
            "{a:?} {status:?}"
        );
    }
}

#[test]
fn hinge_reports_its_own_spin_without_the_doorway_turn() {
    let mut app = run(linked(
        [-0.5, 0., 0.],
        [20., 0., 0.5],
        ConstraintSpec::of(ConstraintKind::Hinge, Mode::ThreeD),
    ));
    let (a, b) = (id(&app, "a"), id(&app, "b"));
    app.world_mut().entity_mut(b).insert(rp::LockedAxes::all());
    app.world_mut().get_mut::<rp::Velocity>(a).unwrap().angular = Vec3::Z;
    app.world_mut().entity_mut(a).insert(rp::Damping::default());
    for _ in 0..30 {
        app.update();
        let status = joints::status("a", "link").unwrap();
        let pose = app.world().get::<PhysicsPose>(a).unwrap().0;
        let angle = pose.rotation.to_euler(EulerRot::ZYX).0.to_degrees();
        assert!(
            (status.position - angle).abs() < 0.01
                && (status.speed - 1_f32.to_degrees()).abs() < 0.1,
            "{status:?} vs {angle}"
        );
    }
}

#[test]
fn loaded_joint_releases_on_break_and_excludes_its_own_contacts() {
    let mut p = linked([-0.25, 0., 0.], [20., 0., 0.25], default());
    p.world.gravity = [0., -9.81, 0.];
    let mut app = run(p);
    let a = id(&app, "a");
    app.world_mut().entity_mut(a).insert(rp::LockedAxes::all());
    for _ in 0..20 {
        app.update();
    }
    let state = joints::status("a", "link").unwrap();
    assert!(state.force > 0.1 && state.position < 0.005, "{state:?}");
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("a", "b")
    );
    joints::run_op("a", "break|link", 0.).unwrap();
    app.update();
    assert!(joints::status("a", "link").unwrap().broken);
    launch(&mut app, "b", Vec3::Z * 3.);
    for _ in 0..8 {
        app.update();
    }
    assert!(pos(&app, "b").z > 0.55);
}

#[test]
fn dynamic_handover_emits_one_enter_stays_and_one_exit() {
    let mut app = run(pair([1.; 2], 0.));
    launch(&mut app, "a", Vec3::X * 6.);
    let mut phases = Vec::new();
    for tick in 0..13 {
        if tick == 10 {
            launch(&mut app, "b", Vec3::Z * 9.);
        }
        app.update();
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        if tick < 10 {
            assert_eq!(engine.contacts.pairs_between("a", "b"), 1, "{tick}");
        }
        for event in engine.contacts.deliver(u64::MAX) {
            phases.push(event.phase);
        }
    }
    assert!(pos(&app, "a").x > 19.);
    assert_eq!(phases.first(), Some(&ContactPhase::Enter));
    assert_eq!(phases.last(), Some(&ContactPhase::Exit));
    assert!(
        phases[1..phases.len() - 1]
            .iter()
            .all(|&p| p == ContactPhase::Stay),
        "{phases:?}"
    );
}

#[test]
fn a_fast_impact_keeps_the_distance_travelled_before_contact() {
    let mut p = pair([1.; 2], 1.);
    p.actor_mut("a")
        .unwrap()
        .components
        .placement_mut()
        .position[0] = -0.65;
    let mut app = run(p);
    launch(&mut app, "a", Vec3::X * 60.);
    app.update();
    let a = pos(&app, "a");
    let b = pos(&app, "b");
    assert!(
        (a.x + 0.25).abs() < 0.003 && (b.z - 1.35).abs() < 0.003,
        "{a:?} {b:?}"
    );
    let va = speed(&app, "a");
    let vb = speed(&app, "b");
    let events = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    assert!(
        vb.linear.distance(60. * Vec3::Z) < 0.01
            && va.linear.length() < 0.01
            && va.angular.length() < 0.01
            && vb.angular.length() < 0.01,
        "{a:?} {b:?}, {va:?} {vb:?} {:?}",
        events[0].seen_by("a").unwrap().payload
    );
}

#[test]
fn off_centre_contact_wakes_and_spins_a_sleeping_body() {
    let mut p = pair([1.; 2], 0.);
    p.actor_mut("b")
        .unwrap()
        .components
        .placement_mut()
        .position[1] = 0.75;
    let mut app = run(p);
    let b = id(&app, "b");
    app.world_mut().entity_mut(b).insert(rp::Sleeping {
        sleeping: true,
        ..default()
    });
    launch(&mut app, "a", Vec3::X * 6.);
    app.update();
    let v = speed(&app, "b");
    assert!(v.linear.z > 0.5 && v.angular.x < -0.5, "{v:?}");
    assert!(!app.world().get::<rp::Sleeping>(b).unwrap().sleeping);
    assert!((speed(&app, "a").linear.x + v.linear.z - 6.).abs() < 0.001);
}

#[test]
fn wide_face_is_clipped_to_all_four_edges_of_the_opening() {
    let mut app = run(pair([1.; 2], 0.));
    for (name, half) in [("a", [0.5, 2., 2.]), ("b", [2., 2., 0.5])] {
        let e = id(&app, name);
        app.world_mut()
            .entity_mut(e)
            .insert(rp::Collider::cuboid(half[0], half[1], half[2]));
    }
    launch(&mut app, "a", Vec3::X * 3.);
    app.update();
    let events = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    let hit = events[0].seen_by("a").unwrap().payload.unwrap();
    assert_eq!(hit.points.len(), 4, "{hit:?}");
    for p in &hit.points {
        assert!(
            (p.point[1].abs() - 1.5).abs() < 0.001 && (p.point[2].abs() - 1.).abs() < 0.001,
            "{hit:?}"
        );
    }
}

#[test]
fn changing_filters_and_sensors_retires_the_contact_joint() {
    let mut app = run(pair([1.; 2], 0.));
    let b = id(&app, "b");
    let count = |app: &mut App| {
        app.world_mut()
            .query::<&rp::RapierContextJoints>()
            .single(app.world())
            .unwrap()
            .impulse_joints
            .len()
    };
    app.update();
    assert_eq!(count(&mut app), 1);
    app.world_mut().entity_mut(b).insert(rp::Sensor);
    app.update();
    assert_eq!(count(&mut app), 0);
    app.world_mut().entity_mut(b).remove::<rp::Sensor>();
    app.update();
    assert_eq!(count(&mut app), 1);
    app.world_mut()
        .entity_mut(b)
        .insert(rp::CollisionGroups::new(rp::Group::ALL, rp::Group::NONE));
    app.update();
    assert_eq!(count(&mut app), 0);
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("a", "b")
    );
}

#[test]
fn sliding_friction_is_limited_in_the_plane_not_per_axis() {
    let mut app = run(pair([1.; 2], 0.));
    for name in ["a", "b"] {
        let e = id(&app, name);
        app.world_mut().entity_mut(e).insert((
            rp::LockedAxes::ROTATION_LOCKED,
            rp::Friction::coefficient(0.5),
        ));
    }
    launch(&mut app, "a", Vec3::new(6., 3., 4.));
    app.update();
    let a = speed(&app, "a").linear;
    let b = speed(&app, "b").linear;
    assert!(b.distance(Vec3::new(-1.2, 0.9, 3.)) < 0.005, "{a:?} {b:?}");
    assert!(a.distance(Vec3::new(3., 2.1, 2.8)) < 0.005, "{a:?} {b:?}");
}

#[test]
fn a_joint_routes_through_two_turns_and_returns_to_an_ordinary_joint() {
    let mut p = linked([-0.5, 0., 0.], [40.5, 0., 0.], default());
    let vault = p.actor_mut("vault").unwrap();
    vault.components.placement_mut().position[2] = 0.5;
    let mut room = vault.components.room().unwrap().clone();
    room.depth = 1.;
    room.doorway_3d = RoomDoorway3 {
        to: "loft".into(),
        face: RoomFace::Front,
        to_face: RoomFace::Left,
        ..default()
    };
    vault.components.insert(ActorComponent::Room { room });
    let mut loft = cuboid("loft", [44., 0., 0.], [1.; 3], BodyKind::None);
    loft.components.insert(ActorComponent::Room {
        room: RoomSpec {
            size: [8.; 2],
            depth: 8.,
            ..default()
        },
    });
    p.add_actor(loft);
    let mut app = run(p);
    for name in ["a", "b"] {
        launch(&mut app, name, Vec3::X * 6.);
    }
    for tick in 0..22 {
        app.update();
        let state = joints::status("a", "link").unwrap();
        assert!(state.position < 0.002, "{tick}: {state:?}");
    }
    assert!(pos(&app, "a").x > 40.5);
    assert!((pos(&app, "b").x - pos(&app, "a").x - 2.).abs() < 0.002);
    let joint = app
        .world_mut()
        .query::<&rp::ImpulseJoint>()
        .single(app.world())
        .unwrap();
    assert!(joint.data.as_ref().raw.second_to_first.is_none());
}

#[test]
fn a_face_outside_either_jamb_or_lintel_cannot_push_through() {
    for (y, z) in [(0., 1.75), (2.25, 0.)] {
        let mut p = pair([1.; 2], 0.);
        p.actor_mut("a")
            .unwrap()
            .components
            .placement_mut()
            .position = [-0.25, y, z];
        p.actor_mut("b")
            .unwrap()
            .components
            .placement_mut()
            .position = [20. - z, y, 0.75];
        let mut app = run(p);
        launch(&mut app, "a", Vec3::X * 6.);
        app.update();
        assert_eq!(speed(&app, "b").linear, Vec3::ZERO);
        assert!(
            !app.world()
                .non_send::<Engine>()
                .contacts
                .is_touching("a", "b")
        );
    }
}

#[test]
fn breaking_a_weld_in_the_hall_drops_the_stack_in_the_loft() {
    let mut p = linked(
        [-0.5, 0.875, 0.],
        [20., 0.875, 0.5],
        ConstraintSpec {
            break_torque: Some(1.),
            ..default()
        },
    );
    p.world.gravity = [0., -9.81, 0.];
    add_loft(&mut p, [20., 0., 0.5], 1.);
    for (name, y) in [("lower", 0.375), ("upper", 0.875)] {
        p.add_actor(cuboid(name, [40., y, 0.], [0.5; 3], BodyKind::Dynamic));
    }
    let mut app = run(p);
    let a = id(&app, "a");
    app.world_mut().entity_mut(a).insert(rp::LockedAxes::all());
    for tick in 0..180 {
        app.update();
        let top = pos(&app, "upper");
        let state = joints::status("a", "link").unwrap();
        assert!(
            state.position < 0.01 && (top.y - 0.875).abs() < 0.02,
            "{tick} {top:?} {state:?}"
        );
        assert!(
            app.world().non_send::<Engine>().contacts.grounded("lower"),
            "{tick} {top:?}"
        );
        if tick == 60 {
            assert!(state.force > 0.1 && !state.broken, "{state:?}");
        }
    }
    // Apply a twist around the vertical axis while the stack loads the weld.
    let b = id(&app, "b");
    app.world_mut().entity_mut(b).insert((
        rp::Sleeping::default(),
        rp::ExternalForce {
            torque: Vec3::Y * 10.,
            ..default()
        },
    ));
    app.update();
    let state = joints::status("a", "link").unwrap();
    assert!(state.broken, "{state:?}");
    app.world_mut().entity_mut(b).remove::<rp::ExternalForce>();
    for _ in 0..12 {
        app.update();
    }
    for name in ["b", "lower", "upper"] {
        let v = speed(&app, name);
        assert!(v.linear.y < -1., "{name} {v:?}");
    }
}

#[test]
fn trigger_stays_one_pair_on_a_round_trip_without_pushing() {
    use blockloom_core::physics::ContactKind;
    for (kind, sensor) in [
        (BodyKind::Static, "zone"),
        (BodyKind::Kinematic, "zone"),
        (BodyKind::Dynamic, "zone"),
        (BodyKind::Static, "cube"),
    ] {
        let mut p = rooms(RoomFace::Back);
        p.add_actor(cuboid("cube", [-0.3, 0., 0.], [1.; 3], BodyKind::Dynamic));
        p.add_actor(cuboid("zone", [20., 0., 0.25], [1., 1., 0.5], kind));
        let mut app = run(p);
        let entity = id(&app, sensor);
        app.world_mut().entity_mut(entity).insert(rp::Sensor);
        launch(&mut app, "cube", Vec3::X * 6.);
        let mut phases = Vec::new();
        for tick in 0..17 {
            if tick == 6 {
                assert!((pos(&app, "cube").z - 0.3).abs() < 0.001);
                launch(&mut app, "cube", -Vec3::Z * 6.);
            }
            app.update();
            let mut engine = app.world_mut().non_send_mut::<Engine>();
            for event in engine.contacts.deliver(u64::MAX) {
                assert_eq!(
                    event.kind,
                    ContactKind::Trigger,
                    "{kind:?} {sensor} tick {tick}"
                );
                assert!(event.payload.is_none());
                phases.push(event.phase);
            }
        }
        assert!((pos(&app, "cube").x + 0.8).abs() < 0.001);
        assert!(speed(&app, "zone").linear.length() < 0.001);
        assert!(phases.len() >= 14, "{kind:?} {sensor} {phases:?}");
        assert_eq!(phases[0], ContactPhase::Enter);
        assert_eq!(phases.last(), Some(&ContactPhase::Exit));
        assert!(
            phases[1..phases.len() - 1]
                .iter()
                .all(|p| *p == ContactPhase::Stay),
            "{kind:?} {sensor} {phases:?}"
        );
    }
}

#[test]
fn planned_trigger_clips_to_the_opening_and_keeps_its_collider_id() {
    use blockloom_core::physics::{ColliderShape, ColliderSpec, ContactKind, ExitReason};
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid(
        "cube",
        [-0.2, 0., 0.],
        [1., 4., 4.],
        BodyKind::Dynamic,
    ));
    p.add_actor(cuboid(
        "zone",
        [20., 0., 0.2],
        [4., 4., 0.4],
        BodyKind::None,
    ));
    for (name, at) in [
        ("hidden", [0.2, 0., 0.]),
        ("jamb", [21.4, 0., 0.2]),
        ("lintel", [20., 1.8, 0.2]),
    ] {
        let mut actor = cuboid(name, at, [0.2; 3], BodyKind::Static);
        actor.components.set_physics(Physics {
            trigger: true,
            ..actor.physics()
        });
        p.add_actor(actor);
    }
    let library = p.physics.materials.clone();
    let mut shape = ColliderSpec::new(ColliderShape::Box {
        size: [4., 4., 0.4],
    });
    shape.trigger = true;
    let zone = p
        .active_scene_mut()
        .add_collider("zone", shape, &library)
        .unwrap();
    let mut app = run(p);
    app.update();
    let events = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    assert_eq!(events.len(), 1, "{events:?}");
    let event = events[0].seen_by("zone").unwrap();
    assert_eq!(event.a.collider, zone);
    assert_eq!(event.kind, ContactKind::Trigger);
    assert_eq!(event.phase, ContactPhase::Enter);
    let cube = id(&app, "cube");
    app.world_mut()
        .entity_mut(cube)
        .insert(rp::ColliderDisabled);
    app.update();
    let exits = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    assert_eq!(exits.len(), 1);
    assert_eq!(exits[0].phase, ContactPhase::Exit);
    assert_eq!(exits[0].reason, Some(ExitReason::ColliderDisabled));
}

#[test]
fn trigger_uses_actual_shape_overlap_and_collision_groups_only() {
    use blockloom_core::physics::ContactKind;
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("ball", [-0.32, 0., 0.], [1.; 3], BodyKind::Dynamic));
    p.add_actor(cuboid("zone", [20., 0.8, 0.45], [1.; 3], BodyKind::Static));
    let mut app = run(p);
    let ball = id(&app, "ball");
    let zone = id(&app, "zone");
    app.world_mut()
        .entity_mut(ball)
        .insert(rp::Collider::ball(0.5));
    app.world_mut().entity_mut(zone).insert((
        rp::Collider::ball(0.5),
        rp::Sensor,
        rp::SolverGroups::new(rp::Group::ALL, rp::Group::NONE),
    ));
    launch(&mut app, "ball", Vec3::X * 6.);
    // The boxes overlap two ticks before the spheres touch.
    for expected in [None, None, Some(ContactPhase::Enter)] {
        app.update();
        let events = app
            .world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX);
        assert_eq!(events.first().map(|e| e.phase), expected, "{events:?}");
        assert!(events.iter().all(|e| e.kind == ContactKind::Trigger));
    }
    app.world_mut()
        .entity_mut(zone)
        .insert(rp::CollisionGroups::new(rp::Group::ALL, rp::Group::NONE));
    app.update();
    let events = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].phase, ContactPhase::Exit);
}

#[test]
fn joint_disabling_solid_contacts_still_allows_trigger_events() {
    use crate::physics_install::PlannedCollider;
    use blockloom_core::physics::ContactKind;
    let mut app = run(linked([-0.15, 0., 0.], [20., 0., 0.15], default()));
    let shape = app
        .world_mut()
        .query::<(Entity, &PlannedCollider)>()
        .iter(app.world())
        .find(|(_, c)| c.actor == "a")
        .unwrap()
        .0;
    app.world_mut().entity_mut(shape).insert(rp::Sensor);
    app.update();
    let events = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].kind, ContactKind::Trigger);
    assert_eq!(events[0].phase, ContactPhase::Enter);
    assert!(events[0].payload.is_none());
}

#[test]
fn kinematic_overhang_uses_the_triggers_active_collision_types() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("arm", [-0.1, 0., 0.], [1.; 3], BodyKind::Kinematic));
    p.add_actor(cuboid("zone", [20., 0., 0.2], [0.2; 3], BodyKind::Static));
    let mut app = run(p);
    let zone = id(&app, "zone");
    app.world_mut().entity_mut(zone).insert(rp::Sensor);
    app.update();
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("arm", "zone")
    );
    app.world_mut()
        .entity_mut(zone)
        .insert(rp::ActiveCollisionTypes::all());
    app.update();
    assert!(
        app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("arm", "zone")
    );
}

#[test]
fn overlapping_pair_changes_kind_when_a_sensor_is_toggled() {
    use blockloom_core::physics::ContactKind;
    let mut p = pair([1.; 2], 0.);
    // Give the faces a real overlap even after the first solver correction.
    p.actor_mut("b")
        .unwrap()
        .components
        .placement_mut()
        .position[2] = 0.65;
    let mut app = run(p);
    let b = id(&app, "b");
    for kind in [
        ContactKind::Collision,
        ContactKind::Trigger,
        ContactKind::Collision,
    ] {
        if kind == ContactKind::Trigger {
            app.world_mut().entity_mut(b).insert(rp::Sensor);
        } else {
            app.world_mut().entity_mut(b).remove::<rp::Sensor>();
        }
        app.update();
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        let events = engine.contacts.deliver(u64::MAX);
        let entered = events.iter().find(|e| e.phase == ContactPhase::Enter);
        assert_eq!(entered.map(|e| e.kind), Some(kind), "{events:?}");
        assert_eq!(engine.contacts.pairs_between("a", "b"), 1);
    }
}

fn split_floor() -> Project {
    let mut p = rooms(RoomFace::Back);
    p.world.gravity = [0., -9.81, 0.];
    p.add_actor(cuboid("cube", [-0.1, 0., 0.], [1.; 3], BodyKind::Dynamic));
    p.add_actor(cuboid(
        "local",
        [-4., -0.75, 0.],
        [8., 0.5, 8.],
        BodyKind::Static,
    ));
    p.add_actor(cuboid(
        "remote",
        [20., -0.75, 4.],
        [8., 0.5, 8.],
        BodyKind::Static,
    ));
    p
}

#[test]
fn stationary_proxy_shares_the_load_with_the_local_floor() {
    let mut app = run(split_floor());
    for _ in 0..40 {
        app.update();
    }
    let sim = app
        .world_mut()
        .query::<&bevy_rapier3d::plugin::context::RapierContextSimulation>()
        .single(app.world())
        .unwrap();
    let mut loads = Vec::new();
    for pair in sim
        .narrow_phase
        .contact_pairs()
        .filter(|p| p.has_any_active_contact())
    {
        let m = &pair.manifolds()[0];
        assert_eq!(m.data.solver_contacts.len(), 4);
        assert_eq!(
            m.points.iter().filter(|p| p.data.impulse > 0.).count(),
            2,
            "{m:?}"
        );
        loads.push(pair.total_impulse_magnitude());
    }
    assert_eq!(loads.len(), 2);
    assert!((loads[0] / loads[1] - 1.).abs() < 0.01, "{loads:?}");
    let engine = app.world().non_send::<Engine>();
    for floor in ["local", "remote"] {
        assert!(engine.contacts.is_touching("cube", floor));
    }
}

#[test]
fn resizing_an_opening_reclips_stationary_contacts_that_tick() {
    let mut app = run(split_floor());
    for _ in 0..90 {
        app.update();
    }
    // A narrow opening excludes all four remote corners. The proxy pose is unchanged.
    for (width, touching) in [(0.5, false), (2., true)] {
        app.world_mut()
            .resource_mut::<crate::tiles::Level>()
            .rooms
            .get_mut("hall")
            .unwrap()
            .doorway_3d
            .size[0] = width;
        app.update();
        let engine = app.world().non_send::<Engine>();
        assert!(engine.contacts.is_touching("cube", "local"));
        assert_eq!(engine.contacts.is_touching("cube", "remote"), touching);
    }
}

#[test]
fn stationary_copies_track_surface_changes_and_replaced_shapes() {
    let mut app = run(split_floor());
    let source = id(&app, "remote");
    let mut copies = app.world_mut().query::<(Entity, &DoorProxy)>();
    let mut copy = |app: &App| {
        copies
            .iter(app.world())
            .find(|(_, key)| key.source == source)
            .unwrap()
            .0
    };
    app.update();
    app.update();
    let proxy = copy(&app);
    for (friction, mask) in [(0.7, rp::Group::NONE), (0.1, rp::Group::ALL)] {
        let mat = rp::Friction::coefficient(friction);
        let groups = rp::CollisionGroups::new(rp::Group::ALL, mask);
        let skin = rp::ContactSkin(friction * 0.001);
        app.world_mut()
            .entity_mut(source)
            .insert((mat, groups, skin));
        app.update();
        assert_eq!(copy(&app), proxy);
        let world = app.world();
        assert_eq!(world.get::<rp::Friction>(proxy), Some(&mat));
        assert_eq!(world.get::<rp::CollisionGroups>(proxy), Some(&groups));
        assert_eq!(world.get::<rp::ContactSkin>(proxy).unwrap().0, skin.0);
        assert_eq!(
            world
                .non_send::<Engine>()
                .contacts
                .is_touching("cube", "remote"),
            mask == rp::Group::ALL
        );
    }
    app.world_mut()
        .entity_mut(source)
        .insert(rp::Collider::cuboid(0.1, 0.1, 0.1));
    app.update();
    assert!(!app.world().entities().contains(proxy));
    app.world_mut()
        .entity_mut(source)
        .insert(rp::Collider::cuboid(4., 0.25, 4.));
    app.update();
    assert_ne!(copy(&app), proxy);
}

#[test]
fn one_floor_keeps_its_copies_in_two_other_rooms() {
    let mut p = split_floor();
    let mut loft = cuboid("loft", [40., 0., 4.], [1.; 3], BodyKind::None);
    loft.components.insert(ActorComponent::Room {
        room: RoomSpec {
            size: [8.; 2],
            depth: 8.,
            doorway_3d: RoomDoorway3 {
                face: RoomFace::Back,
                to: "hall".into(),
                to_face: RoomFace::Right,
                to_offset: [2.5, 0.],
                ..default()
            },
            ..default()
        },
    });
    p.add_actor(loft);
    let mut app = run(p);
    let floor = id(&app, "local");
    let mut copies = app.world_mut().query::<(&DoorProxy, &Transform)>();
    for _ in 0..6 {
        app.update();
        let mut positions = copies
            .iter(app.world())
            .filter(|(key, _)| key.source == floor)
            .map(|(_, pose)| pose.translation.x)
            .collect::<Vec<_>>();
        positions.sort_by(f32::total_cmp);
        assert_eq!(positions.len(), 2, "{positions:?}");
        assert!((positions[0] - 20.).abs() < 0.01 && positions[1] > 37.);
    }
}

#[test]
fn a_stationary_floor_can_start_moving_and_retire() {
    let mut app = run(split_floor());
    for _ in 0..30 {
        app.update();
    }
    let source = id(&app, "remote");
    let mut query = app.world_mut().query::<(&DoorProxy, &rp::RigidBody)>();
    let mut kind = |app: &App| {
        query
            .iter(app.world())
            .find(|(key, _)| key.source == source)
            .map(|(_, kind)| *kind)
    };
    assert_eq!(kind(&app), Some(rp::RigidBody::Fixed));
    app.world_mut()
        .entity_mut(source)
        .insert(rp::RigidBody::KinematicPositionBased);
    app.update();
    assert_eq!(kind(&app), Some(rp::RigidBody::KinematicPositionBased));
    app.world_mut()
        .get_mut::<PhysicsPose>(source)
        .unwrap()
        .0
        .translation
        .y += 0.04;
    app.update();
    assert!(speed(&app, "cube").linear.y > 0.1);
    app.world_mut()
        .entity_mut(source)
        .insert(rp::ColliderDisabled);
    app.update();
    assert!(kind(&app).is_none());
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("cube", "remote")
    );
}

fn rotor(face: RoomFace, reverse: bool, y: f32, z: f32) -> Project {
    let mut p = rooms(face);
    let vault = |x: f32, y: f32| {
        if face == RoomFace::Bottom {
            [20. - z, x, -y]
        } else {
            [20. - z, y, x]
        }
    };
    let (pivot, block) = if reverse {
        (vault(0.28, 0.), [-0.21, y, z])
    } else {
        ([-0.28, 0., z], vault(0.21, y))
    };
    let bar = if face == RoomFace::Bottom && reverse {
        [0.08, 0.08, 1.96]
    } else {
        [0.08, 1.96, 0.08]
    };
    for (name, at, size) in [("bar", pivot, bar), ("block", block, [0.2; 3])] {
        let mut actor = cuboid(name, at, size, BodyKind::Dynamic);
        actor.components.set_physics(Physics {
            mass: Some(1.),
            ..actor.physics()
        });
        p.add_actor(actor);
    }
    p
}

fn spin(app: &mut App, name: &str, omega: Vec3) {
    let entity = id(app, name);
    app.world_mut()
        .get_mut::<rp::Velocity>(entity)
        .unwrap()
        .angular = omega;
}

#[test]
fn a_spinning_bar_hits_between_ticks_from_either_room() {
    for (face, reverse) in [
        (RoomFace::Back, false),
        (RoomFace::Back, true),
        (RoomFace::Bottom, false),
        (RoomFace::Bottom, true),
    ] {
        let mut app = run(rotor(face, reverse, 0.79, 0.));
        let block = id(&app, "block");
        let start = pos(&app, "block");
        app.world_mut().entity_mut(block).insert(rp::Sleeping {
            sleeping: true,
            ..default()
        });
        // The tip starts inside its room and swings past the block in a single tick.
        spin(
            &mut app,
            "bar",
            -64. * if reverse { Vec3::X } else { Vec3::Z },
        );
        app.update();
        let bar = speed(&app, "bar");
        let block_speed = speed(&app, "block");
        let (a, b) = if reverse {
            (block_speed.linear, bar.linear)
        } else {
            (bar.linear, block_speed.linear)
        };
        let impulse = if face == RoomFace::Bottom {
            Vec3::new(b.y, -b.z, -b.x)
        } else {
            Vec3::new(b.z, b.y, -b.x)
        };
        assert!(
            impulse.x > 1.,
            "{face:?}, reverse {reverse}: {bar:?} {block_speed:?}"
        );
        assert!((a + impulse).length() < 0.001, "{a:?} {impulse:?}");
        assert!(!app.world().get::<rp::Sleeping>(block).unwrap().sleeping);
        let events = app
            .world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX);
        assert_eq!(events.len(), 1, "{events:?}");
        let hit = events[0].seen_by("bar").unwrap().payload.unwrap();
        assert!((hit.impulse - impulse.length()).abs() < 0.001, "{hit:?}");
        assert_eq!(hit.points.len(), 2);
        assert!(
            hit.points.iter().all(|p| p.separation.abs() < 0.0001),
            "{face:?}, reverse {reverse}: {hit:?}"
        );
        // At first touch the top near corner is one bar half-width from its axis.
        let corner = Vec2::new(0.39, 0.89);
        let angle = corner.x.atan2(corner.y) - (0.04 / corner.length()).asin();
        let remaining = (1. - angle / std::f32::consts::FRAC_PI_4) / 60.;
        let end = start + block_speed.linear * remaining;
        assert!(pos(&app, "block").distance(end) < 0.005, "{end:?}");
        let up = if face == RoomFace::Bottom && reverse {
            -Vec3::Z
        } else {
            Vec3::Y
        };
        assert!((Vec3::from(hit.normal).dot(up) + angle.sin()).abs() < 0.001);
        assert!(
            Vec3::from(hit.normal).dot(hit.relative_velocity.into()) < -10.,
            "{hit:?}"
        );
        assert!(
            hit.points
                .iter()
                .all(|p| (0.68..0.90).contains(&Vec3::from(p.point).dot(up))),
            "{hit:?}"
        );
    }
}

#[test]
fn a_rotational_bound_alone_cannot_generate_contacts() {
    for (omega, y, z) in [
        (64., 0.7, 0.),
        (-64., 1.2, 0.),
        (-64., 0.7, 1.2),
        (-12., 0.7, 0.),
        // The free spin would reach this block, but the 45-degree step cap stops it.
        (-64., 0.15, 0.),
    ] {
        let mut app = run(rotor(RoomFace::Back, false, y, z));
        spin(&mut app, "bar", omega * Vec3::Z);
        app.update();
        assert_eq!(speed(&app, "block").linear, Vec3::ZERO);
        assert!(
            !app.world()
                .non_send::<Engine>()
                .contacts
                .is_touching("bar", "block")
        );
    }
}

fn add_compound_bar(p: &mut Project) -> blockloom_core::physics::ColliderId {
    use blockloom_core::physics::{ColliderShape, ColliderSpec, RigidbodySpec};
    p.add_actor(cuboid("bar", [-0.28, 0.9, 0.], [0.1; 3], BodyKind::None));
    let library = p.physics.materials.clone();
    let scene = p.active_scene_mut();
    scene
        .set_rigidbody(
            "bar",
            RigidbodySpec {
                max_angular_velocity: 60.,
                ..default()
            },
            &library,
        )
        .unwrap();
    let mut add = |y| {
        let mut point = ColliderSpec::new(ColliderShape::Sphere { radius: 0.08 });
        point.center[1] = y;
        scene.add_collider("bar", point, &library).unwrap()
    };
    let tip = add(0.);
    let _ = add(-1.8);
    tip
}

#[test]
fn a_child_sweeps_about_the_compound_mass_centre() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid(
        "block",
        [20., 0.79, 0.21],
        [0.2; 3],
        BodyKind::Dynamic,
    ));
    let tip = add_compound_bar(&mut p);
    let mut app = run(p);
    app.update();
    let mass = app
        .world()
        .get::<rp::ReadMassProperties>(id(&app, "bar"))
        .unwrap();
    assert!(
        (mass.local_center_of_mass.y + 0.9).abs() < 0.001,
        "{mass:?}"
    );
    spin(&mut app, "bar", -45. * Vec3::Z);
    app.update();
    assert!(
        speed(&app, "block").linear.z > 0.1,
        "{:?}",
        speed(&app, "block")
    );
    let events = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    assert_eq!(events.len(), 1, "{events:?}");
    let event = &events[0];
    assert!(event.a.collider == tip || event.b.collider == tip);
    let hit = event.seen_by("bar").unwrap().payload.unwrap();
    assert!(hit.impulse > 0.);
    assert!(hit.relative_velocity[0] < -30., "{hit:?}");
}

#[test]
fn a_torque_impulse_can_start_a_sweep_in_the_same_tick() {
    let mut app = run(rotor(RoomFace::Back, false, 0.79, 0.));
    let bar = id(&app, "bar");
    app.world_mut().entity_mut(bar).insert(rp::ExternalImpulse {
        torque_impulse: -Vec3::Z * 14.,
        ..default()
    });
    app.update();
    assert!(
        speed(&app, "block").linear.z > 1.,
        "{:?}",
        speed(&app, "bar")
    );
    assert!(
        app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("bar", "block")
    );
}

#[test]
fn two_bars_swing_into_one_another_through_the_opening() {
    let mut p = rooms(RoomFace::Back);
    for (name, at) in [("a", [-0.28, 0., 0.]), ("b", [20., 0., 0.28])] {
        p.add_actor(cuboid(name, at, [0.08, 1.96, 0.08], BodyKind::Dynamic));
    }
    let mut app = run(p);
    spin(&mut app, "a", -30. * Vec3::Z);
    spin(&mut app, "b", -30. * Vec3::X);
    app.update();
    let (a, b) = (speed(&app, "a"), speed(&app, "b"));
    assert!(a.linear.x < -1. && b.linear.z > 1., "{a:?} {b:?}");
    assert!((a.linear + Vec3::new(b.linear.z, b.linear.y, -b.linear.x)).length() < 0.001);
    let events = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    assert_eq!(events.len(), 1);
    assert!(events[0].payload.as_ref().unwrap().impulse > 0.);
}

#[test]
fn a_glancing_hit_late_in_the_arc_transfers_an_impulse_only_on_contact() {
    let angle = 0.69_f32;
    for (r, skin) in [(0.716_f32, 0.), (0.7215, 0.), (0.716, 0.006)] {
        let mut p = rooms(RoomFace::Back);
        add_compound_bar(&mut p);
        let at = [20., r * angle.cos(), r * angle.sin() - 0.28];
        let mut ball = cuboid("ball", at, [0.2; 3], BodyKind::Dynamic);
        ball.components.set_visual(Visual::Sphere {
            color: "#ffffff".into(),
            radius: 0.1,
        });
        ball.components.set_physics(Physics {
            mass: Some(1.),
            ..ball.physics()
        });
        p.add_actor(ball);
        let mut app = run(p);
        let ball = id(&app, "ball");
        app.world_mut()
            .entity_mut(ball)
            .insert(rp::ContactSkin(skin));
        app.update();
        spin(&mut app, "bar", -45. * Vec3::Z);
        app.update();
        let v = speed(&app, "ball").linear;
        let delta = pos(&app, "ball") - Vec3::from_array(at);
        let events = app
            .world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX);
        if r + skin < 0.72 {
            assert!(events.is_empty() && v == Vec3::ZERO, "{events:?}");
            continue;
        }
        assert_eq!(events.len(), 1, "r {r} skin {skin}");
        let hit = events[0].seen_by("bar").unwrap().payload.unwrap();
        assert!(
            hit.impulse > 0.1 && v.length() > 0.1,
            "v {v:?} delta {delta:?} {hit:?}"
        );
        let entry = angle - ((0.9 * 0.9 + r * r - (0.18 + skin).powi(2)) / (1.8 * r)).acos();
        let after = 1. / 60. - entry / 45.;
        assert!(
            (delta - v * after).length() < 0.001,
            "v {v:?} delta {delta:?} {hit:?}"
        );
    }
}

#[test]
fn distant_scenery_rechecks_changed_children_and_openings() {
    let mut app = run(rooms(RoomFace::Back));
    let world = app.world_mut();
    let parent = |world: &mut World, x| {
        world
            .spawn((Transform::from_xyz(x, 0., 0.), rp::RigidBody::Fixed))
            .id()
    };
    let far = parent(world, -6.);
    let near = parent(world, -1.);
    let small = || rp::Collider::cuboid(0.2, 0.2, 0.2);
    let tile = world
        .spawn((Transform::IDENTITY, small(), ChildOf(far)))
        .id();
    let mut schedule = Schedule::default();
    schedule.add_systems(crate::doorways3::sync);
    let mut copies = world.query::<&DoorProxy>();
    let mut check = |world: &mut World, expected| {
        for _ in 0..2 {
            schedule.run(world);
            assert_eq!(
                copies.iter(world).filter(|key| key.source == tile).count(),
                expected
            );
        }
    };
    check(world, 0);
    world.entity_mut(tile).insert(ChildOf(near));
    check(world, 1);
    world.entity_mut(tile).insert(ChildOf(far));
    check(world, 0);
    world.get_mut::<Transform>(far).unwrap().translation.x = -1.;
    check(world, 1);
    world.get_mut::<Transform>(far).unwrap().translation.x = -6.;
    check(world, 0);
    world
        .entity_mut(tile)
        .insert(rp::ColliderScale::Absolute(Vec3::splat(16.)));
    check(world, 1);
    world.entity_mut(tile).remove::<rp::ColliderScale>();
    check(world, 0);
    world
        .entity_mut(tile)
        .insert(rp::Collider::cuboid(3.5, 0.1, 0.1));
    check(world, 1);
    world.entity_mut(tile).insert(small());
    check(world, 0);
    for (height, expected) in [(8., 1), (3., 0)] {
        world
            .resource_mut::<crate::tiles::Level>()
            .rooms
            .get_mut("hall")
            .unwrap()
            .doorway_3d
            .size[1] = height;
        check(world, expected);
    }
}

#[test]
fn adding_a_sensor_can_reach_previously_distant_scenery() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("remote", [-6., 0., 0.], [0.2; 3], BodyKind::Static));
    p.add_actor(cuboid(
        "arm",
        [20., 0., 0.2],
        [0.2, 0.2, 14.],
        BodyKind::Dynamic,
    ));
    let mut app = run(p);
    for _ in 0..3 {
        app.update();
    }
    let arm = id(&app, "arm");
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("arm", "remote")
    );
    app.world_mut().entity_mut(arm).insert(rp::Sensor);
    app.update();
    assert!(
        app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("arm", "remote")
    );
    app.world_mut().entity_mut(arm).remove::<rp::Sensor>();
    app.update();
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("arm", "remote")
    );
}

#[test]
fn link_refresh_tracks_room_transforms_edits_and_removals() {
    use crate::tiles::Level;
    let mut app = run(rooms(RoomFace::Back));
    let hall = id(&app, "hall");
    let vault = id(&app, "vault");
    let world = app.world_mut();
    let mut schedule = Schedule::default();
    schedule.add_systems(crate::doorways3::sync);
    let mut check = |world: &mut World, want: Option<Vec3>| {
        for _ in 0..2 {
            schedule.run(world);
            let doors = world.resource::<crate::doorways3::Doorways3>();
            let from = -Vec3::X;
            let goal = doors
                .exit(from, Vec3::X, 5.)
                .map(|(t, map)| crate::doorways3::map_point(map, from + Vec3::X * t));
            assert_eq!(goal, want);
        }
    };
    check(world, Some(Vec3::new(20., 0., 0.)));
    world.get_mut::<Transform>(vault).unwrap().translation.x += 3.;
    check(world, Some(Vec3::new(23., 0., 0.)));
    world.get_mut::<Transform>(hall).unwrap().translation.y += 2.;
    check(world, None);
    let edit = |world: &mut World, name: &str| {
        let mut level = world.resource_mut::<Level>();
        let door = &mut level.rooms.get_mut("hall").unwrap().doorway_3d;
        door.to = name.into();
        door.offset[1] = -2.;
        door.to_offset[0] = 1.;
    };
    edit(world, "vault");
    let shifted = Some(Vec3::new(24., 0., 0.));
    check(world, shifted);
    edit(world, "missing");
    check(world, None);
    edit(world, "vault");
    check(world, shifted);
    let room = world.resource_mut::<Level>().rooms.remove("vault").unwrap();
    check(world, None);
    world
        .resource_mut::<Level>()
        .rooms
        .insert("vault".into(), room);
    check(world, shifted);
    world.despawn(vault);
    check(world, None);
}

#[test]
fn the_3d_doorways_sample_sends_one_crate_both_ways_after_pack_loading() {
    use blockloom_core::pack::GamePack;
    let p = blockloom_core::physics::sample::build("doorways", "Relay", Mode::ThreeD).unwrap();
    let saved = serde_json::to_string(&GamePack::new(p)).unwrap();
    let p = GamePack::from_json(&saved, "3D relay").unwrap().project;
    let camera = p
        .actors
        .iter()
        .find(|a| a.name == "Camera")
        .unwrap()
        .id
        .clone();
    let overview = Transform::from_translation(p.world.camera.position.into())
        .looking_at(p.world.camera.look_at.into(), Vec3::Y);
    let name = p
        .actors
        .iter()
        .find(|a| a.name == "Crate")
        .unwrap()
        .id
        .clone();
    let mut app = run(p);
    let original = id(&app, &name);
    let press = |app: &mut App, key: &str| {
        app.world_mut()
            .non_send_mut::<Engine>()
            .fire(blockloom_core::vm::Event::Key(key.into()));
    };
    app.update();
    let view = |app: &App| *app.world().get::<Transform>(id(app, &camera)).unwrap();
    let check_overview = |pose: Transform| {
        assert!(pose.translation.abs_diff_eq(overview.translation, 0.001));
        assert!(
            pose.rotation.angle_between(overview.rotation).abs() < 0.002,
            "{pose:?}"
        );
    };
    check_overview(view(&app));
    for _ in 0..2 {
        for (go, retract) in [("d", "a"), ("s", "w")] {
            let from_hall = go == "d";
            press(&mut app, if from_hall { "2" } else { "3" });
            for _ in 0..3 {
                app.update();
            }
            let pose = view(&app);
            let face = if from_hall {
                Vec3::new(-0.5, 0., 0.)
            } else {
                Vec3::new(3., -3., 0.)
            };
            assert!(
                pose.forward().dot((face - pose.translation).normalize()) > 0.99,
                "{go}: {pose:?}"
            );
            press(&mut app, go);
            let mut in_shaft = go == "s";
            let mut crossings = 0;
            for tick in 0..165 {
                app.update();
                let p = pos(&app, &name);
                assert!(p.z.abs() < 0.025, "{go} {tick} {p:?}");
                if (p.x > 0.) != in_shaft {
                    in_shaft = !in_shaft;
                    crossings += 1;
                }
                if in_shaft {
                    assert!((p.x - 3.).abs() < 0.025 && p.y >= -3., "{go} {tick} {p:?}");
                } else {
                    assert!(p.y.abs() < 0.025 && p.x <= -0.5, "{go} {tick} {p:?}");
                }
            }
            assert_eq!(crossings, 1, "{go}");
            assert_eq!(id(&app, &name), original);
            let p = pos(&app, &name);
            assert!(if go == "d" { p.y > 1. } else { p.x < -4.5 }, "{go} {p:?}");
            press(&mut app, retract);
        }
        press(&mut app, "1");
        for _ in 0..80 {
            app.update();
        }
        check_overview(view(&app));
    }
}
