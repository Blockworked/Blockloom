//! The rider and the translating support need not transfer on the same tick.
use super::*;

fn platform(hz: u32, turn: [f32; 3], offset: f32) {
    let (mut app, frame) = deck_at_rate(Some(turn), -0.731, offset, hz);
    let support = id(&app, "deck");
    let rider = id(&app, "rider");
    let episode = motor::state_of("rider").unwrap().support_episode;
    let start = pos(&app, "rider");
    let mut player_at = None;
    let mut deck_at = None;
    let v = 3. * Vec3::X;
    let dt = (hz as f32).recip();
    let mut drift = 0_f32;
    let owner = |crossed: bool| if crossed { frame } else { Transform::IDENTITY };
    for i in 1..=hz * 2 / 5 {
        drive_deck(
            &mut app,
            support,
            owner(deck_at.is_some()).rotation * v * dt,
        );
        let crossed = tick(&mut app);
        let state = motor::state_of("rider").unwrap();
        let doors = app.world().resource::<Doorways3>();
        if crossed {
            assert!(player_at.replace(i).is_none());
            let receipt = doors.receipts[&rider];
            close(receipt.incoming.linear, v, 0.01);
            close(receipt.outgoing.linear, frame.rotation * v, 0.01);
        }
        if doors.receipts.contains_key(&support) {
            assert!(deck_at.replace(i).is_none());
        }
        let room = owner(player_at.is_some());
        let normal = room.rotation * Vec3::Y;
        let expected = room.transform_point(start + v * (i as f32 * dt));
        let position = pos(&app, "rider");
        drift = drift.max(position.distance(expected));
        assert!(
            state.grounded
                && state.support_continuous
                && state.support.as_deref() == Some("deck")
                && state.support_episode == episode
                && state.last_events.is_empty()
                && state.warning.is_none()
                && drift < 0.001,
            "{turn:?}, {hz} Hz, offset {offset}, tick {i}, {position} vs {expected}, {state:?}"
        );
        close(state.ground_normal.into(), normal, 0.001);
        assert!(
            (state.slope - normal.y.clamp(-1., 1.).acos().to_degrees()).abs() < 0.05,
            "{state:?}"
        );
        close(
            controller::last_move("rider").unwrap().velocity.into(),
            room.rotation * v,
            0.01,
        );
    }
    assert_eq!(
        player_at.unwrap().cmp(&deck_at.unwrap()),
        0_f32.total_cmp(&offset)
    );
    let here = pos(&app, "rider");
    let carrier = frame.rotation * v;
    drive_deck(&mut app, support, carrier * dt);
    motor::run_op("rider", "jump", [0.; 3]).unwrap();
    let up = Vec3::Y * (2_f32 * 9.81 * 0.3).sqrt();
    let mut jumps = 0;
    let mut leaves = 0;
    for i in 1..=hz / 6 {
        assert!(!tick(&mut app));
        let state = motor::state_of("rider").unwrap();
        assert!(
            !state.grounded && state.support.is_none() && state.warning.is_none(),
            "{state:?}"
        );
        jumps += usize::from(state.last_events.contains(&motor::MotorEvent::Jump));
        leaves += usize::from(state.last_events.contains(&motor::MotorEvent::LeftGround));
        close(state.carrier.into(), carrier, 0.01);
        close(state.external.into(), Vec3::ZERO, 0.001);
        let time = i as f32 * dt;
        let ballistic = here + (carrier + up + 0.5 * G * time) * time;
        close(pos(&app, "rider"), ballistic, 0.001);
        close(
            controller::last_move("rider").unwrap().velocity.into(),
            carrier + up + G * time,
            0.01,
        );
    }
    eprintln!(
        "ramp {turn:?}, {hz} Hz, offset {offset}, player {player_at:?}, support {deck_at:?}, drift {drift} m, jumps {jumps}, departures {leaves}"
    );
    assert_eq!(jumps, 1);
    assert_eq!(leaves, 0);
}

#[test]
fn a_translating_floor_can_become_a_ramp_before_or_after_its_rider() {
    for hz in [30, 60, 120] {
        for turn in [TILT, [-21., 37., 14.]] {
            for offset in [0., -0.24, 0.24] {
                platform(hz, turn, offset);
            }
        }
    }
}

#[test]
fn a_ramp_steeper_than_the_motor_permits_is_not_a_walkable_transfer() {
    let (mut app, _) = deck_at_rate(Some([60., 37., 0.]), -0.317, 0., 60);
    let support = id(&app, "deck");
    let mut stopped = false;
    for _ in 0..12 {
        let at = pos(&app, "rider");
        drive_deck(&mut app, support, 0.05 * Vec3::X);
        assert!(!tick(&mut app));
        let state = motor::state_of("rider").unwrap();
        if state
            .warning
            .as_ref()
            .is_some_and(|w| w.contains("gravity turn"))
        {
            close(pos(&app, "rider"), at, 1e-5);
            stopped = true;
            break;
        }
    }
    assert!(stopped);
}
