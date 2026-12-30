#[cfg(not(target_os = "android"))]
mod material;

use super::*;
use crate::engine::Engine;
use blockloom_core::{scene::Mode, sense};
use std::time::{Duration, Instant};

fn sample(jump: bool, moving: bool) -> InputSample {
    let mut input = InputSample::default();
    // Force reliable fallback so a subsequent ACK fences this whole batch.
    for i in 0..24 {
        input
            .actions
            .insert(format!("{i:050}"), ActionInput::default());
    }
    for (name, held) in [("Jump", jump), ("Move", moving)] {
        let value = if held { 1. } else { 0. };
        input.actions.insert(
            name.into(),
            ActionInput {
                held,
                value,
                vector: [value, 0.],
            },
        );
    }
    input
}

fn deliver(app: &mut App, guest: &mut LanClient, batch: &[(u64, bool, bool)]) {
    let mut e = app.world_mut().non_send_mut::<Engine>();
    let tick = e.lan.tick;
    assert!(guest.state().unwrap().tick < tick);
    let host = e.lan.host.as_mut().unwrap();
    let id = host.guests()[0];
    for &(t, jump, moving) in batch {
        guest.send_input(t, sample(jump, moving)).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    while guest.state().unwrap().tick < tick || host.snapshot_flight(id).is_some() {
        host.poll();
        guest.poll().unwrap();
        assert!(
            Instant::now() < deadline,
            "pending batch before host tick {tick}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn catch_up_edges_and_input_expiry_on_a_live_host() {
    let mut project =
        blockloom_core::physics::sample::build("lan-co-op", "Players", Mode::TwoD).unwrap();
    project.multiplayer.announce = false;
    let (mut app, _editor, target) = tests::open_host_with(&project, Default::default());
    let mut guest = LanClient::connect(
        Invite::decode(&target.invite).unwrap(),
        decode_hash(&target.trusted).unwrap(),
        Default::default(),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !guest
        .state()
        .is_some_and(|s| s.seats.get(&1).is_some_and(|seat| !seat.motor.is_empty()))
    {
        app.update();
        guest.poll().unwrap();
        assert!(Instant::now() < deadline, "guest never got its motor");
        std::thread::sleep(Duration::from_millis(1));
    }
    app.update();
    deliver(&mut app, &mut guest, &[(1, false, false)]);
    app.update();
    let burst: Vec<_> = (2..=7).map(|t| (t, t == 2, t >= 3)).collect();
    deliver(&mut app, &mut guest, &burst);
    app.update();
    let action = |name: &str| sense::read(|s| s.actions[name]);
    let jump = action("Jump P2");
    assert!(jump.pressed && jump.released && !jump.held);
    let walking = action("Move P2");
    assert!(walking.pressed && walking.held && !walking.released);
    let steps = &app.world().resource::<crate::motor::SeatSteps>().0[&1];
    assert_eq!(steps.len(), 2);
    assert!(steps[0].jump_held && !steps[1].jump_held);
    assert_eq!((steps[0].stick, steps[1].stick), ([0.; 2], [1., 0.]));

    // Drain the four queued inputs, then stop sending altogether.
    for _ in 0..4 {
        app.update();
        assert!(!action("Move P2").pressed);
    }
    for n in 1..=127 {
        app.update();
        let movement = action("Move P2");
        assert_eq!(movement.held, n < 30);
        assert!(!movement.pressed && !movement.released);
    }
    deliver(&mut app, &mut guest, &[(135, true, true)]);
    let before = &guest.state().unwrap().seats[&1];
    assert_eq!(before.input_tick, 7);
    assert!(before.motor.is_empty());
    app.update();
    assert_eq!(action("Jump P2"), Default::default());
    assert_eq!(action("Move P2"), Default::default());
    let steps = &app.world().resource::<crate::motor::SeatSteps>().0[&1];
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0], crate::motor::SeatStep::default());

    deliver(&mut app, &mut guest, &[(136, false, false)]);
    let blocked = &guest.state().unwrap().seats[&1];
    assert_eq!(blocked.input_tick, 135);
    assert!(blocked.motor.is_empty());
    app.update();
    deliver(&mut app, &mut guest, &[(137, true, true)]);
    let ready = &guest.state().unwrap().seats[&1];
    assert_eq!(ready.input_tick, 136);
    assert!(!ready.motor.is_empty());
    app.update();
    assert!(action("Jump P2").pressed && action("Move P2").pressed);
    app.update();
    assert!(!action("Jump P2").pressed && !action("Move P2").pressed);
}
