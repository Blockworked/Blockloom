//! Jump from a turning, translating deck before it brakes. The launch
//! samples the support at the foot at t=0 and never follows its later arc.
use super::*;

#[test]
fn a_turning_launch_uses_the_foot_velocity_at_release() {
    for hz in [30, 60, 120] {
        for spin in [3., -3.] {
            for moving in [false, true] {
                launch(hz, spin, moving);
            }
        }
    }
}

fn launch(hz: u32, spin: f32, moving: bool) {
    let (mut p, frame) = floor(hz, TILT, Vec3::new(-0.417, 0.62, 0.));
    let motion = if moving {
        PortalMotion {
            period: 8.,
            velocity: [0., 0., 0.25],
            angular_velocity: [15., 0., 0.],
            to_velocity: [0.18, -0.3, 0.14],
            to_angular_velocity: [0., 40., -14.],
        }
    } else {
        PortalMotion::default()
    };
    if moving {
        set_motion(&mut p, motion);
    }
    p.add_actor(cuboid(
        "deck",
        [-0.817, -0.1, 0.],
        [1.5, 0.2, 1.],
        BodyKind::Kinematic,
    ));
    let mut app = run(p);
    for _ in 0..12 {
        assert!(!tick(&mut app));
    }
    let rider = id(&app, "rider");
    let platform = id(&app, "deck");
    let phase = app.world().resource::<Doorways3>().elapsed as f32;
    let start = pos(&app, "rider");
    let pivot = pos(&app, "deck");
    let facing = app.world().get::<PhysicsPose>(rider).unwrap().0.rotation;
    let foot = start.with_y(0.);
    let dt = (hz as f32).recip();
    let linear = 3.5 * Vec3::X;
    let angular = spin * Vec3::Y;
    let carrier = linear + angular.cross(foot - pivot);
    let launch = carrier + Vec3::Y * (-2. * G.y * 0.3).sqrt();
    let at = |t: f32| start + (launch + 0.5 * G * t) * t;
    // The inlet rolls around its normal on the constant-speed part of the shuttle.
    let event = -start.x / launch.x;
    let d = phase + event;
    assert!(d < 1.);
    let [v, w] = [motion.velocity, motion.to_velocity].map(Vec3::from);
    let [a, b] = [motion.angular_velocity, motion.to_angular_velocity]
        .map(|q| Vec3::from(q.map(f32::to_radians)));
    let r = Quat::from_scaled_axis(b * d) * frame.rotation * Quat::from_scaled_axis(-a * d);
    let x = at(event) - v * d;
    let exit = frame.translation + w * d + r * x;
    let drift = w + b.cross(r * x) - r * (v + a.cross(x));
    let out = r * (launch + G * event) + drift;
    assert_eq!(motor::support_of("rider").as_deref(), Some("deck"));
    let mut target = app.world().get::<PhysicsPose>(platform).unwrap().0;
    target.translation += linear * dt;
    target.rotation = Quat::from_scaled_axis(angular * dt);
    app.world_mut().get_mut::<PhysicsPose>(platform).unwrap().0 = target;
    *app.world_mut()
        .get_mut::<GlobalTransform>(platform)
        .unwrap() = GlobalTransform::from(target);
    motor::run_op("rider", "jump", [0.; 3]).unwrap();
    let mut peak = 0_f32;
    let mut peak_v = 0_f32;
    let mut count = 0;
    for i in 1..=hz / 4 {
        if tick(&mut app) {
            count += 1;
            let receipt = app.world().resource::<Doorways3>().receipts[&rider];
            assert!(((i as f32 - 1. + receipt.fraction) * dt - event).abs() < 1e-4);
            close(receipt.incoming.linear, launch + G * event, 0.01);
            close(receipt.outgoing.linear, out, 0.01);
            close(receipt.after.translation, exit, 0.001);
        }
        let state = motor::state_of("rider").unwrap();
        let t = i as f32 * dt;
        let (position, velocity, transport) = if t < event {
            (at(t), launch + G * t, carrier)
        } else {
            let s = t - event;
            (
                exit + (out + 0.5 * G * s) * s,
                out + G * s,
                r * carrier + drift,
            )
        };
        assert!(
            !state.grounded && state.support.is_none() && state.warning.is_none(),
            "{state:?}"
        );
        if i == 1 {
            assert_eq!(state.last_events, vec![motor::MotorEvent::Jump]);
            let now = app.world().get::<PhysicsPose>(rider).unwrap().0.rotation;
            assert!(
                now.angle_between(facing) < 0.001,
                "takeoff followed deck yaw {now:?} vs {facing:?}"
            );
        } else {
            assert!(state.last_events.is_empty());
        }
        let actual = pos(&app, "rider");
        let speed = Vec3::from(controller::last_move("rider").unwrap().velocity);
        peak = peak.max(actual.distance(position));
        peak_v = peak_v.max(speed.distance(velocity));
        assert!(
            peak < 0.001 && peak_v < 0.01,
            "{hz} Hz spin {spin}, moving {moving}, tick {i}, {actual:?} vs {position:?}, {speed:?} vs {velocity:?}, carrier {:?} vs {transport:?}",
            state.carrier
        );
        close(state.carrier.into(), transport, 0.01);
        close(state.external.into(), Vec3::ZERO, 0.001);
    }
    assert_eq!(count, 1);
    eprintln!(
        "rotating release {hz} Hz, spin {spin}, moving {moving}, drift {peak} m, velocity {peak_v} m/s"
    );
}
