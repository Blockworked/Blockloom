//! The source lip sweeps a rider at rest. Independent straight-leg reference.
use super::*;

const PIVOT: Vec3 = Vec3::new(-0.317, 0.62, 0.21);
const ENTER: f32 = -PIVOT.x;

struct Flight {
    frame: Transform,
    target: Vec3,
    spin: f32,
}

impl Flight {
    fn turn(&self, t: f32) -> Quat {
        Quat::from_rotation_y(self.spin * t) * self.frame.rotation
    }

    fn image(&self, t: f32) -> Vec3 {
        self.frame.translation + self.target * t + self.turn(t) * (PIVOT + t * Vec3::X)
    }

    fn velocity(&self, t: f32) -> Vec3 {
        let offset = self.turn(t) * (PIVOT + t * Vec3::X);
        self.target + self.turn(t) * Vec3::X + (self.spin * Vec3::Y).cross(offset)
    }
}

fn shuttle(hz: u32, spin: f32, deck: Option<Vec3>) -> (App, Flight) {
    let (mut project, frame) = scene(Some(TURN), 2., PIVOT);
    project.world.fixed_rate = hz as f32;
    let target = frame.rotation * Vec3::new(0.4, 0., 0.3);
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.continuous.as_mut().unwrap().motion = Some(PortalMotion {
        period: 4.,
        velocity: Vec3::NEG_X.to_array(),
        to_velocity: target.to_array(),
        to_angular_velocity: [0., spin, 0.],
        ..default()
    });
    hall.components.insert(ActorComponent::Room { room });
    if let Some(at) = deck {
        project.world.gravity = [0., -9.81, 0.];
        project.add_actor(cuboid(
            "deck",
            at.to_array(),
            [1.5, 0.2, 1.],
            BodyKind::Kinematic,
        ));
    }
    (
        run(project),
        Flight {
            frame,
            target,
            spin: spin.to_radians(),
        },
    )
}

fn free(spin: f32) {
    for hz in [30, 60, 120] {
        let (mut app, path) = shuttle(hz, spin, None);
        let rider = id(&app, "rider");
        let mut count = 0;
        for _ in 0..(hz * 9 / 20) {
            let crossed = tick(&mut app);
            let doors = app.world().resource::<Doorways3>();
            let t = doors.elapsed as f32;
            if crossed {
                count += 1;
                let event = doors.receipts[&rider];
                let time = doors.previous_elapsed as f32 + event.fraction / hz as f32;
                assert!((time - ENTER).abs() <= 1e-4, "{event:?}");
                close(event.after.translation, path.image(ENTER), 0.001);
                close(event.linear_bias, path.velocity(ENTER), 0.001);
                close(event.outgoing.linear, path.velocity(ENTER), 0.001);
            }
            let velocity = if count == 0 {
                Vec3::ZERO
            } else {
                path.velocity(ENTER)
            };
            let expected = if count == 0 {
                PIVOT
            } else {
                path.image(ENTER) + velocity * (t - ENTER)
            };
            close(pos(&app, "rider"), expected, 0.001);
            let state = motor::state_of("rider").unwrap();
            close(state.carrier.into(), velocity, 0.001);
            close(state.external.into(), Vec3::ZERO, 0.001);
            close(
                controller::last_move("rider").unwrap().velocity.into(),
                velocity,
                0.001,
            );
        }
        assert_eq!(count, 1);
    }
}

#[test]
fn a_translating_pair_catches_a_stationary_capsule_then_releases_it() {
    free(0.);
}

#[test]
fn a_rotating_exit_imparts_its_point_velocity_once() {
    free(35.);
}

#[test]
fn a_turning_entry_catches_the_rider_while_decelerating() {
    // At t=0.21 on a 1.2 s shuttle the scalar excursion is 0.198 s and rate is 0.6.
    let event = 0.21;
    let speed = 60_f32.to_radians();
    let angle = speed * 0.198;
    let start = Vec3::new(-0.45 * angle.tan(), 0.1, 0.45);
    for hz in [30, 60, 120] {
        let (mut project, frame) = scene(Some(TURN), 2., start);
        project.world.fixed_rate = hz as f32;
        let hall = project.actor_mut("hall").unwrap();
        let mut room = hall.components.room().unwrap().clone();
        room.doorway_3d.continuous.as_mut().unwrap().motion = Some(PortalMotion {
            period: 1.2,
            angular_velocity: [0., -60., 0.],
            ..default()
        });
        hall.components.insert(ActorComponent::Room { room });
        let mut app = run(project);
        let radial = frame.rotation * Quat::from_rotation_y(angle) * start;
        let velocity = (0.6 * speed * Vec3::Y).cross(radial);
        let mut count = 0;
        for _ in 0..hz / 2 {
            let crossed = tick(&mut app);
            let doors = app.world().resource::<Doorways3>();
            if crossed {
                count += 1;
                let receipt = doors.receipts[&id(&app, "rider")];
                let time = doors.previous_elapsed as f32 + receipt.fraction / hz as f32;
                assert!((time - event).abs() <= 1e-4, "{receipt:?}");
                close(receipt.linear_bias, velocity, 0.001);
            }
            let time = doors.elapsed as f32;
            if time >= event {
                close(
                    pos(&app, "rider"),
                    frame.translation + radial + (time - event) * velocity,
                    0.001,
                );
                close(
                    motor::state_of("rider").unwrap().carrier.into(),
                    velocity,
                    0.001,
                );
            }
        }
        assert_eq!(count, 1);
    }
}

fn release(spin: f32) {
    for hz in [30, 60, 120] {
        let (mut app, path) = shuttle(hz, spin, Some(Vec3::new(-0.72, -0.1, 0.)));
        let deck = id(&app, "deck");
        let mut episode = None;
        let mut crossed = false;
        let mut launch = None;
        for _ in 0..(hz * 9 / 20) {
            let t0 = app.world().resource::<Doorways3>().elapsed as f32;
            if t0 > 0.36 && launch.is_none() {
                motor::run_op("rider", "jump", [0.; 3]).unwrap();
                launch = Some(t0);
            }
            if tick(&mut app) {
                assert!(!crossed);
                crossed = true;
            }
            let doors = app.world().resource::<Doorways3>();
            let t = doors.elapsed as f32;
            assert!(!doors.receipts.contains_key(&deck));
            let horizontal = |p: Vec3| p - p.y * Vec3::Y;
            let state = motor::state_of("rider").unwrap();
            if let Some(time) = launch {
                assert!(!state.grounded);
                close(state.carrier.into(), path.velocity(time), 0.01);
                let expected = path.image(time) + path.velocity(time) * (t - time);
                close(horizontal(pos(&app, "rider")), horizontal(expected), 0.001);
            } else if t > 0.16 {
                assert_eq!(state.support.as_deref(), Some("deck"), "{t}: {state:?}");
                assert!(state.grounded && state.support_continuous, "{t}: {state:?}");
                assert_eq!(
                    *episode.get_or_insert(state.support_episode),
                    state.support_episode
                );
                let expected = if crossed { path.image(t) } else { PIVOT };
                close(horizontal(pos(&app, "rider")), horizontal(expected), 0.001);
            }
        }
        assert!(crossed && launch.is_some());
    }
}

#[test]
fn a_remote_foot_follows_the_translating_image_until_takeoff() {
    release(0.);
}

#[test]
fn a_remote_foot_follows_the_rotating_image_until_takeoff() {
    release(35.);
}

#[test]
fn the_same_material_anchor_survives_both_ownership_orders() {
    for offset in [-0.09, 0., 0.09] {
        let origin = Vec3::new(PIVOT.x + offset, -0.1, PIVOT.z);
        let (mut app, path) = shuttle(60, 20., Some(origin));
        let deck = id(&app, "deck");
        let mut deck_events = 0;
        let mut rider_events = 0;
        let mut episode = None;
        for i in 1..=29 {
            let t = app.world().resource::<Doorways3>().elapsed as f32 + DT;
            if deck_events != 0 {
                // The prescribed deck continues in its new chart from its accepted pose.
                let world = app.world_mut();
                let mut pose = world.get::<PhysicsPose>(deck).unwrap().0;
                pose.translation = path.image(t) + path.turn(t) * (origin - PIVOT);
                pose.rotation = path.turn(t);
                world.get_mut::<PhysicsPose>(deck).unwrap().0 = pose;
                *world.get_mut::<GlobalTransform>(deck).unwrap() = GlobalTransform::from(pose);
            }
            if i == 29 {
                motor::run_op("rider", "jump", [0.; 3]).unwrap();
            }
            rider_events += usize::from(tick(&mut app));
            deck_events += usize::from(
                app.world()
                    .resource::<Doorways3>()
                    .receipts
                    .contains_key(&deck),
            );
            let state = motor::state_of("rider").unwrap();
            if i == 29 {
                assert!(!state.grounded);
                // The pivot travels along the prescribed chord. The anchor turns about it.
                let pivot = |s| path.image(s) + path.turn(s) * (origin - PIVOT);
                let radius = path.image(t - DT) - pivot(t - DT);
                let release = (pivot(t) - pivot(t - DT)) / DT + (path.spin * Vec3::Y).cross(radius);
                close(state.carrier.into(), release, 0.001);
                let expected = path.image(t - DT) + release * DT;
                let diff = pos(&app, "rider") - expected;
                assert!(diff.x.hypot(diff.z) <= 0.001, "{offset} takeoff {diff:?}");
            } else if i > 8 {
                assert_eq!(
                    state.support.as_deref(),
                    Some("deck"),
                    "{offset} at tick {i}: {state:?}"
                );
                assert!(
                    state.support_continuous && state.last_events.is_empty(),
                    "{offset} at tick {i}: {state:?}"
                );
                assert_eq!(
                    state.support_episode,
                    *episode.get_or_insert(state.support_episode)
                );
            }
            let expected = if rider_events == 0 {
                PIVOT
            } else {
                path.image(t)
            };
            let diff = pos(&app, "rider") - expected;
            assert!(
                diff.x.hypot(diff.z) <= 0.001,
                "{offset} at tick {i}: {diff:?}"
            );
        }
        assert_eq!((rider_events, deck_events), (1, 1));
    }
}

#[test]
fn a_moving_image_clips_the_relative_wall_speed_before_or_after_the_turn() {
    for (start, distance, crosses) in [(-0.23, 0.24, false), (-0.1, 0.475, true)] {
        let (mut project, frame) = scene(Some(TURN), 2., Vec3::X * start);
        let hall = project.actor_mut("hall").unwrap();
        let mut room = hall.components.room().unwrap().clone();
        let bias = Vec3::X * 3.;
        room.doorway_3d.continuous.as_mut().unwrap().motion = Some(PortalMotion {
            to_velocity: (frame.rotation * bias).to_array(),
            ..default()
        });
        hall.components.insert(ActorComponent::Room { room });
        let mut wall = cuboid(
            "wall",
            frame.transform_point(Vec3::X * distance).to_array(),
            [0.1, 3., 2.],
            BodyKind::Static,
        );
        wall.components.placement_mut().rotation = [0., -53., 0.];
        project.add_actor(wall);
        let mut app = zero_gravity(project, false);
        motor::run_op("rider", "push", [12., 0., 0.]).unwrap();
        assert_eq!(tick(&mut app), crosses);
        let doors = app.world().resource::<Doorways3>();
        let shift = bias * doors.elapsed as f32;
        let end = Vec3::X * (distance - 0.05 - 0.25 - 0.02);
        let expected = if crosses {
            let receipt = doors.receipts[&id(&app, "rider")];
            assert!((receipt.fraction - 0.5).abs() < 0.001);
            frame.transform_point(end)
        } else {
            end - shift
        };
        close(pos(&app, "rider"), expected, 0.001);
        let state = motor::state_of("rider").unwrap();
        close(
            state.carrier.into(),
            if crosses { Vec3::ZERO } else { -bias },
            0.01,
        );
        close(state.external.into(), Vec3::ZERO, 0.01);
        let last = controller::last_move("rider").unwrap();
        assert_eq!(last.hits.len(), 1);
        assert_eq!(last.hits[0].actor, "wall");
        if crosses {
            let witness =
                frame.rotation.inverse() * (Vec3::from(last.hits[0].point) - frame.translation);
            assert!((witness.x - (distance - 0.05)).abs() < 0.001, "{witness:?}");
        }
    }
}
