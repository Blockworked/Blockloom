//! Native KCC against the same actors unfolded in one room.
use super::*;
use crate::doorways3::Doorways3;
use blockloom_core::{
    physics::{
        controller::{self, CharacterControllerSpec},
        motor::{self, CharacterMotorSpec, MotorOwner, MoveSpace},
    },
    tilemap::{ContinuousPortal, PortalMotion},
};

mod gravity;
mod moving;

const DT: f32 = 1. / 60.;
const TURN: [f32; 3] = [0., 37., 0.];
const TILT: [f32; 3] = [17., 37., -11.];

fn close(measured: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        measured.distance(expected) <= tolerance,
        "{measured:?} vs {expected:?}"
    );
}

fn scene(turn: Option<[f32; 3]>, width: f32, at: Vec3) -> (Project, Transform) {
    let mut project = rooms(RoomFace::Back);
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    let door = &mut room.doorway_3d;
    door.size = [width, 4.5];
    let frame = if let Some(to_rotation) = turn {
        door.continuous = Some(ContinuousPortal {
            to_rotation,
            ..default()
        });
        let [x, y, z] = to_rotation.map(f32::to_radians);
        let rotation = Quat::from_euler(EulerRot::XYZ, x, y, z)
            * Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        Transform::from_xyz(20., 0., 0.).with_rotation(rotation)
    } else {
        door.to.clear();
        Transform::IDENTITY
    };
    hall.components.insert(ActorComponent::Room { room });
    let mut rider = cuboid("rider", at.to_array(), [0.5, 1.2, 0.5], BodyKind::None);
    rider
        .components
        .insert(ActorComponent::CharacterController {
            controller: CharacterControllerSpec {
                radius: 0.25,
                height: 1.2,
                skin_width: 0.02,
                min_move_distance: 0.,
                ..default()
            },
        });
    rider.components.insert(ActorComponent::CharacterMotor {
        motor: CharacterMotorSpec {
            owner: MotorOwner::Script,
            space: MoveSpace::World,
            external_drag: 0.,
            turn_speed: 0.,
            jump_height: 0.3,
            ..default()
        },
    });
    project.add_actor(rider);
    (project, frame)
}

fn tick(app: &mut App) -> bool {
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert!(doors.stopped.is_none(), "{:?}", doors.stopped);
    doors.receipts.contains_key(&id(app, "rider"))
}

fn zero_gravity(project: Project, reference: bool) -> App {
    let mut app = run(project);
    if reference {
        // The ordinary motor's first tick precedes SetGravity from scene rebuild.
        app.world_mut()
            .run_system_once(|mut worlds: Query<&mut rp::RapierConfiguration>| {
                worlds.single_mut().unwrap().gravity = Vec3::ZERO;
            })
            .unwrap();
    }
    tick(&mut app);
    app
}

#[test]
fn a_tilted_capsule_maps_once_without_room_gap_speed() {
    let trial = |turn| {
        let (project, frame) = scene(turn, 2., Vec3::X * -0.22);
        let mut app = zero_gravity(project, turn.is_none());
        let entity = id(&app, "rider");
        let handle = app
            .world()
            .get::<rp::RapierRigidBodyHandle>(entity)
            .unwrap()
            .0;
        let launch = Vec3::new(9., 0.1, 0.4);
        motor::run_op("rider", "push", launch.to_array()).unwrap();
        let mut crossed = 0;
        let mut trajectory = Vec::new();
        for step in 1..=6 {
            if tick(&mut app) {
                crossed += 1;
                let r = app.world().resource::<Doorways3>().receipts[&entity];
                assert_eq!(step, 2);
                assert!((r.fraction - (0.22 - 9. * DT) / (9. * DT)).abs() < 1e-3);
            }
            let chart = if crossed == 0 {
                Transform::IDENTITY
            } else {
                frame
            };
            let inverse = chart.rotation.inverse();
            trajectory.push(inverse * (pos(&app, "rider") - chart.translation));
            let state = motor::state_of("rider").unwrap();
            close(inverse * Vec3::from(state.external), launch, 1e-4);
            let last = controller::last_move("rider").unwrap();
            close(inverse * Vec3::from(last.velocity), launch, 1e-4);
            let up = controller::spec_of("rider").unwrap().up;
            close(inverse * Vec3::from(up), Vec3::Y, 1e-4);
            assert_eq!(
                app.world()
                    .get::<rp::RapierRigidBodyHandle>(entity)
                    .unwrap()
                    .0,
                handle
            );
        }
        assert_eq!(crossed, usize::from(turn.is_some()));
        motor::run_op("rider", "stop", [0.; 3]).unwrap();
        motor::run_op("rider", "push", (frame.rotation * -launch).to_array()).unwrap();
        let returns = (0..6).filter(|_| tick(&mut app)).count();
        assert_eq!(returns, crossed);
        close(pos(&app, "rider"), Vec3::X * -0.22, 0.001);
        close(
            controller::spec_of("rider").unwrap().up.into(),
            Vec3::Y,
            1e-4,
        );
        trajectory
    };
    let reference = trial(None);
    for turn in [[0.; 3], TURN, TILT] {
        for (measured, expected) in trial(Some(turn)).into_iter().zip(&reference) {
            close(measured, *expected, 0.001);
        }
    }
}

#[test]
fn a_rotated_receiving_wall_blocks_the_leading_cap_before_transfer() {
    let trial = |turn| {
        let (mut project, frame) = scene(turn, 2., Vec3::X * -0.23);
        let mut wall = cuboid(
            "wall",
            frame.transform_point(Vec3::X * 0.2).to_array(),
            [0.1, 3., 2.],
            BodyKind::Static,
        );
        let (x, y, z) = frame.rotation.to_euler(EulerRot::XYZ);
        wall.components.placement_mut().rotation = [x, y, z].map(f32::to_degrees);
        project.add_actor(wall);
        let mut app = zero_gravity(project, turn.is_none());
        motor::run_op("rider", "push", [12., 0., 0.]).unwrap();
        assert!(!tick(&mut app));
        let last = controller::last_move("rider").unwrap();
        let wall = last.hits.iter().find(|h| h.actor == "wall").unwrap();
        close(wall.normal.into(), Vec3::NEG_X, 0.001);
        let state = motor::state_of("rider").unwrap();
        close(state.external.into(), Vec3::ZERO, 0.01);
        pos(&app, "rider")
    };
    let reference = trial(None);
    close(reference, Vec3::X * -0.12, 0.001);
    for turn in [[0.; 3], TURN, TILT] {
        close(trial(Some(turn)), reference, 0.001);
    }
}

#[test]
fn a_nearby_receiving_kinematic_has_one_hit_in_the_rider_chart() {
    let (mut project, _) = scene(Some([0.; 3]), 2., Vec3::X * -0.23);
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.to_face = RoomFace::Left;
    hall.components.insert(ActorComponent::Room { room });
    project
        .actor_mut("vault")
        .unwrap()
        .components
        .placement_mut()
        .position = [4.4, 0., 0.];
    // The gap fits inside one cast's search bounds. The wall is 0.15 m beyond the lip.
    project.add_actor(cuboid(
        "pusher",
        [0.6, 0., 0.],
        [0.1, 3., 2.],
        BodyKind::Kinematic,
    ));
    let mut app = zero_gravity(project, false);
    motor::run_op("rider", "push", [12., 0., 0.]).unwrap();
    assert!(!tick(&mut app));
    close(pos(&app, "rider"), Vec3::X * -0.12, 0.001);
    let last = controller::last_move("rider").unwrap();
    assert_eq!(last.hits.len(), 1);
    assert_eq!(last.hits[0].actor, "pusher");
    assert!((last.hits[0].point[0] - 0.15).abs() <= 0.001);
}

#[test]
fn a_wall_beyond_the_lip_leaves_the_crossing_on_its_original_clock() {
    let (mut project, frame) = scene(Some(TURN), 2., Vec3::X * -0.1);
    let mut wall = cuboid(
        "wall",
        frame.transform_point(Vec3::X * 0.36).to_array(),
        [0.1, 3., 2.],
        BodyKind::Static,
    );
    let (x, y, z) = frame.rotation.to_euler(EulerRot::XYZ);
    wall.components.placement_mut().rotation = [x, y, z].map(f32::to_degrees);
    project.add_actor(wall);
    let mut app = zero_gravity(project, false);
    let rider = id(&app, "rider");
    motor::run_op("rider", "push", [12., 0., 0.]).unwrap();
    assert!(tick(&mut app));
    let receipt = app.world().resource::<Doorways3>().receipts[&rider];
    assert!((receipt.fraction - 0.5).abs() < 0.001, "{receipt:?}");
    close(
        pos(&app, "rider"),
        frame.transform_point(Vec3::X * 0.04),
        0.001,
    );
    let last = controller::last_move("rider").unwrap();
    let hit = last.hits.iter().find(|hit| hit.actor == "wall").unwrap();
    close(hit.normal.into(), frame.rotation * Vec3::NEG_X, 0.001);
    assert!(
        app.world()
            .get::<crate::controller::KinematicPath>(rider)
            .is_some()
    );
    motor::run_op("rider", "stop", [0.; 3]).unwrap();
    assert!(!tick(&mut app));
    assert!(
        app.world()
            .get::<crate::controller::KinematicPath>(rider)
            .is_none()
    );
}

#[test]
fn a_capsule_stops_at_the_first_rim_witness_in_a_narrow_mouth() {
    let (project, _) = scene(Some(TURN), 0.3, Vec3::X * -0.43);
    let mut app = run(project);
    tick(&mut app);
    motor::run_op("rider", "push", [12., 0., 0.]).unwrap();
    for _ in 0..5 {
        assert!(!tick(&mut app));
    }
    // A radius 0.25 cap touches both lips at depth -sqrt(0.25^2 - 0.15^2).
    close(pos(&app, "rider"), Vec3::X * -0.2, 0.001);
}

#[test]
fn refusing_an_unsupported_gravity_turn_spends_no_stance_or_motion() {
    let (mut project, _) = scene(Some(TILT), 2., Vec3::X * -0.04);
    project.world.gravity = [0., -9.81, 0.];
    let mut app = run(project);
    tick(&mut app);
    motor::run_op("rider", "push", [9., 0., 0.]).unwrap();
    motor::run_op("rider", "crouch on", [0.; 3]).unwrap();
    let before = motor::state_of("rider").unwrap();
    let start = pos(&app, "rider");
    assert!(!tick(&mut app));
    close(pos(&app, "rider"), start, 1e-5);
    let after = motor::state_of("rider").unwrap();
    assert_eq!(after.velocity, before.velocity);
    assert_eq!(after.external, before.external);
    assert!(!after.crouching);
    assert!(after.last_events.is_empty());
    assert_eq!(controller::spec_of("rider").unwrap().height, 1.2);
    assert!(after.warning.is_some_and(|msg| msg.contains("gravity")));
}

fn deck(turn: Option<[f32; 3]>, x: f32, offset: f32) -> (App, Transform) {
    deck_at_rate(turn, x, offset, 60)
}

fn deck_at_rate(turn: Option<[f32; 3]>, x: f32, offset: f32, hz: u32) -> (App, Transform) {
    deck_with_motion(turn, x, offset, hz, None)
}

fn deck_with_motion(
    turn: Option<[f32; 3]>,
    x: f32,
    offset: f32,
    hz: u32,
    motion: Option<PortalMotion>,
) -> (App, Transform) {
    let (mut project, frame) = scene(turn, 2., Vec3::new(x + offset, 0.62, 0.));
    if let Some(motion) = motion {
        gravity::set_motion(&mut project, motion);
    }
    project.world.fixed_rate = hz as f32;
    project.world.gravity = [0., -9.81, 0.];
    project.add_actor(cuboid(
        "deck",
        [x, -0.1, 0.],
        [1.5, 0.2, 1.],
        BodyKind::Kinematic,
    ));
    let mut app = run(project);
    for _ in 0..12 {
        assert!(!tick(&mut app));
    }
    assert_eq!(motor::support_of("rider").as_deref(), Some("deck"));
    (app, frame)
}

fn drive_deck(app: &mut App, platform: Entity, delta: Vec3) {
    let world = app.world_mut();
    let mut at = world.get::<PhysicsPose>(platform).unwrap().0;
    at.translation += delta;
    world.get_mut::<PhysicsPose>(platform).unwrap().0 = at;
    *world.get_mut::<GlobalTransform>(platform).unwrap() = GlobalTransform::from(at);
}

#[test]
fn removing_a_deck_collider_cannot_seed_the_next_jump() {
    let (mut app, _) = deck(Some(TURN), -2., 0.);
    let platform = id(&app, "deck");
    drive_deck(&mut app, platform, Vec3::X * 0.05);
    tick(&mut app);
    assert!(motor::state_of("rider").unwrap().support_continuous);
    let handle = app
        .world()
        .get::<rp::RapierRigidBodyHandle>(platform)
        .unwrap()
        .0;
    let child = app
        .world_mut()
        .run_system_once(move |read: rp::ReadRapierContext| {
            let context = read.single().unwrap();
            let shape = context.rigidbody_set.bodies[handle].colliders()[0];
            context.colliders.collider_entity(shape).unwrap()
        })
        .unwrap();
    app.world_mut()
        .entity_mut(child)
        .insert(rp::ColliderDisabled);
    drive_deck(&mut app, platform, Vec3::X * 0.05);
    motor::run_op("rider", "jump", [0.; 3]).unwrap();
    tick(&mut app);
    let state = motor::state_of("rider").unwrap();
    assert!(!state.grounded);
    close(state.carrier.into(), Vec3::ZERO, 1e-5);
}

#[test]
fn a_stationary_fall_lands_relative_to_a_translating_deck() {
    let (mut project, _) = scene(Some(TURN), 2., Vec3::new(-2.5, 0.88, 0.));
    project.world.gravity = [0., -9.81, 0.];
    project.add_actor(cuboid(
        "deck",
        [-2.5, -0.1, 0.],
        [1.5, 0.2, 1.],
        BodyKind::Kinematic,
    ));
    let mut app = run(project);
    let platform = id(&app, "deck");
    let velocity = Vec3::X * 1.5;
    for _ in 0..24 {
        drive_deck(&mut app, platform, velocity * DT);
        tick(&mut app);
        let state = motor::state_of("rider").unwrap();
        if state.landed {
            assert_eq!(state.support.as_deref(), Some("deck"));
            assert_eq!(state.last_events, vec![motor::MotorEvent::Land]);
            close(state.carrier.into(), Vec3::ZERO, 1e-5);
            close(state.velocity.into(), -velocity, 0.01);
            return;
        }
    }
    panic!("the verified deck contact never landed");
}

#[test]
fn a_solver_owned_deck_releases_with_the_live_rapier_twist() {
    let (mut project, _) = scene(Some(TURN), 2., Vec3::new(-1.75, 0.62, 0.));
    project.world.gravity = [0., -9.81, 0.];
    let mut deck = cuboid("deck", [-2., -0.1, 0.], [1.5, 0.2, 1.], BodyKind::Dynamic);
    deck.components.set_physics(Physics {
        gravity_scale: 0.,
        ..deck.physics()
    });
    project.add_actor(deck);
    let mut app = run(project);
    for _ in 0..12 {
        assert!(!tick(&mut app));
    }
    assert_eq!(motor::support_of("rider").as_deref(), Some("deck"));
    let handle = app
        .world()
        .get::<rp::RapierRigidBodyHandle>(id(&app, "deck"))
        .unwrap()
        .0;
    // The impulse changes the solver's twist before a pose delta can observe it.
    app.world_mut()
        .run_system_once(move |mut write: rp::WriteRapierContext| {
            let mut context = write.single_mut().unwrap();
            let body = &mut context.rigidbody_set.bodies[handle];
            body.set_linvel(Vec3::X, true);
            body.set_angvel(2. * Vec3::Y, true);
        })
        .unwrap();
    motor::run_op("rider", "jump", [0.; 3]).unwrap();
    tick(&mut app);
    let state = motor::state_of("rider").unwrap();
    assert!(!state.grounded);
    close(state.carrier.into(), Vec3::new(1., 0., -0.5), 0.001);
}

#[test]
fn the_release_samples_the_deck_surface_instead_of_the_capsule_middle() {
    let (mut app, _) = deck(Some(TURN), -2., 0.);
    let platform = id(&app, "deck");
    let omega = Vec3::Z * 0.6;
    let rotation = Quat::from_scaled_axis(omega * DT);
    app.world_mut()
        .get_mut::<PhysicsPose>(platform)
        .unwrap()
        .0
        .rotation = rotation;
    motor::run_op("rider", "jump", [0.; 3]).unwrap();
    tick(&mut app);
    let s = motor::state_of("rider").unwrap();
    assert!(!s.grounded);
    close(s.carrier.into(), omega.cross(Vec3::Y * 0.1), 0.0001);
}

#[test]
fn jumping_off_a_braking_deck_carries_one_velocity_through_the_turn() {
    let trial = |turn, hz| {
        let (mut app, frame) = deck_at_rate(turn, -1.1, 0., hz);
        let platform = id(&app, "deck");
        let velocity = Vec3::X * 4.;
        let mut crossed = 0;
        let mut trajectory = Vec::new();
        let release = hz / 15;
        for step in 1..=2 * hz / 5 {
            if step <= release {
                drive_deck(&mut app, platform, velocity / hz as f32);
            }
            if step == release {
                motor::run_op("rider", "jump", [0.; 3]).unwrap();
            }
            crossed += usize::from(tick(&mut app));
            let state = motor::state_of("rider").unwrap();
            let chart = if crossed == 0 {
                Transform::IDENTITY
            } else {
                frame
            };
            let inverse = chart.rotation.inverse();
            trajectory.push(inverse * (pos(&app, "rider") - chart.translation));
            if step >= release {
                assert!(!state.grounded);
                close(inverse * Vec3::from(state.carrier), velocity, 0.01);
                close(state.external.into(), Vec3::ZERO, 0.001);
            }
        }
        assert_eq!(crossed, usize::from(turn.is_some()));
        trajectory
    };
    for hz in [30, 60, 120] {
        for (measured, expected) in trial(Some(TURN), hz).into_iter().zip(trial(None, hz)) {
            close(measured, expected, 0.001);
        }
    }
}

#[test]
fn takeoff_before_during_or_after_transfer_inherits_the_same_velocity_once() {
    for release in [4, 5, 6] {
        let (mut app, frame) = deck(Some(TURN), -0.225, 0.);
        let platform = id(&app, "deck");
        let mut crossed = false;
        let mut jumped = 0;
        for step in 1..=12 {
            let velocity = 3. * Vec3::X;
            if step <= release {
                let speed = if crossed {
                    frame.rotation * velocity
                } else {
                    velocity
                };
                drive_deck(&mut app, platform, speed * DT);
            }
            if step == release {
                motor::run_op("rider", "jump", [0.; 3]).unwrap();
            }
            assert_eq!(tick(&mut app), step == 5);
            crossed |= step == 5;
            let state = motor::state_of("rider").unwrap();
            if state.last_events.contains(&motor::MotorEvent::Jump) {
                assert_eq!(step, release);
                jumped += 1;
            }
            if step >= release {
                assert!(!state.grounded);
                let inverse = if crossed {
                    frame.rotation.inverse()
                } else {
                    Quat::IDENTITY
                };
                close(inverse * Vec3::from(state.carrier), velocity, 0.01);
                close(state.external.into(), Vec3::ZERO, 0.001);
            }
        }
        assert_eq!(jumped, 1);
    }
}

#[test]
fn the_same_deck_can_cross_before_with_or_after_its_rider() {
    for offset in [-0.24, 0., 0.24] {
        let (mut app, frame) = deck(Some(TURN), -0.73, offset);
        let platform = id(&app, "deck");
        let mut rider_crossings = 0;
        let mut deck_crossings = 0;
        let start = pos(&app, "rider");
        let episode = motor::state_of("rider").unwrap().support_episode;
        assert_ne!(episode, 0);
        for tick_index in 1..=24 {
            let travel = Vec3::X * (3. * DT);
            let step = if deck_crossings == 0 {
                travel
            } else {
                frame.rotation * travel
            };
            drive_deck(&mut app, platform, step);
            rider_crossings += usize::from(tick(&mut app));
            let doors = app.world().resource::<Doorways3>();
            deck_crossings += usize::from(doors.receipts.contains_key(&platform));
            let at = pos(&app, "rider");
            let unfolded = if rider_crossings == 0 {
                at
            } else {
                frame.rotation.inverse() * (at - frame.translation)
            };
            assert_eq!(
                motor::support_of("rider").as_deref(),
                Some("deck"),
                "tick {tick_index}"
            );
            let state = motor::state_of("rider").unwrap();
            assert_eq!(state.support_episode, episode, "tick {tick_index}");
            assert!(
                state.support_continuous && state.last_events.is_empty(),
                "{state:?}"
            );
            close(unfolded, start + tick_index as f32 * travel, 0.001);
        }
        assert_eq!((rider_crossings, deck_crossings), (1, 1));
    }
}

#[test]
fn a_falling_capsule_loads_the_sheet_without_treating_it_as_a_floor() {
    use blockloom_core::physics::cloth::DeformableSurface;
    for turn in [None, Some(TURN)] {
        let (mut project, _) = scene(turn, 2., Vec3::new(-1.65, 0.85, 0.));
        project.world.gravity = [0., -9.81, 0.];
        let mut sheet = Actor::blank("Canvas", Mode::ThreeD);
        sheet.id = "cloth".into();
        let pose = sheet.components.placement_mut();
        pose.position = [-1.65, 0., 0.475];
        pose.rotation[0] = 90.;
        sheet.components.insert(ActorComponent::DeformableSurface {
            surface: DeformableSurface {
                wind: [0., 9.81, 0.],
                pins: vec![],
                ..default()
            },
        });
        project.add_actor(sheet);
        let mut app = run(project);
        let owner = id(&app, "cloth");
        let mut impulse = 0.;
        for _ in 0..22 {
            assert!(!tick(&mut app));
            let state = motor::state_of("rider").unwrap();
            assert!(!state.landed && !state.grounded && state.support.is_none());
            impulse += app
                .world()
                .get::<crate::cloth::Measurement>(owner)
                .unwrap()
                .normal_impulse;
        }
        let y = pos(&app, "rider").y;
        assert!(y < 0.32 && impulse > 0.01, "rider y={y}, impulse {impulse}");
    }
}
