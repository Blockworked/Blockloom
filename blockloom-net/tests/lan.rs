use blockloom_net::game::{
    ActionInput, ActorState, InputContinuity, InputSample, Invite, LanClient, LanHost, SeatChange,
    Snapshot, ViewInput, build_hash,
};
use blockloom_net::{ClientOptions, Impairment, ServerOptions};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

fn sample() -> Snapshot {
    let a = ActorState {
        id: "player".into(),
        template: "player".into(),
        pose: [0.; 16],
        reset_tick: 0,
        visible: true,
        appearance: b"{}".to_vec(),
    };
    Snapshot {
        epoch: 1,
        tick: 60,
        scene: "First".into(),
        actors: BTreeMap::from([(a.id.clone(), a)]),
        ..Default::default()
    }
}
fn until(host: &mut LanHost, client: &mut LanClient, done: impl Fn(&LanClient) -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        host.poll();
        client.poll().unwrap();
        if done(client) {
            return;
        }
        assert!(Instant::now() < end, "LAN client stalled");
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn late_join_move_spawn_delete_scene_and_close_under_loss() {
    let initial = sample();
    let build = build_hash(b"trusted fixture");
    let impairment = Impairment {
        loss: 0.05,
        delay: Duration::from_millis(10),
        jitter: Duration::from_millis(5),
        ..Default::default()
    };
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        initial.clone(),
        ServerOptions {
            impairment,
            ..Default::default()
        },
    )
    .unwrap();
    let invite = Invite::decode(&host.invite().encode()).unwrap();
    let mut c = LanClient::connect(
        invite,
        build,
        ClientOptions {
            impairment,
            ..Default::default()
        },
    )
    .unwrap();
    until(&mut host, &mut c, |c| c.state() == Some(&initial));
    let mut next = initial.clone();
    next.tick += 1;
    next.actors.get_mut("player").unwrap().pose[0] = 12.;
    let mut clone = next.actors["player"].clone();
    clone.id = "clone".into();
    next.actors.insert(clone.id.clone(), clone);
    host.publish(next.clone()).unwrap();
    until(&mut host, &mut c, |c| c.state() == Some(&next));
    next.tick += 1;
    next.actors.remove("player");
    host.publish(next.clone()).unwrap();
    until(&mut host, &mut c, |c| c.state() == Some(&next));
    next.epoch = 2;
    next.tick = 0;
    next.dimension = 1;
    next.scene = "Next".into();
    next.actors.clear();
    host.publish(next.clone()).unwrap();
    until(&mut host, &mut c, |c| c.state() == Some(&next));
    assert_eq!(host.guests().len(), 1);
    host.close();
    assert!(host.guests().is_empty());
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        host.poll();
        if c.poll().is_err() {
            break;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn wrong_admission_and_build_cannot_receive_state() {
    let build = build_hash(b"fixture");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        ServerOptions::default(),
    )
    .unwrap();
    assert!(LanClient::connect(host.invite().clone(), [0; 32], ClientOptions::default()).is_err());
    let mut invite = host.invite().clone();
    invite.token = [0; 32];
    let mut c = LanClient::connect(invite, build, ClientOptions::default()).unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        host.poll();
        if c.poll().is_err() {
            break;
        }
        assert!(c.state().is_none());
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(host.guests().is_empty());
}
#[test]
fn bind_failure_and_interface_validation_are_explicit() {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    assert!(
        LanHost::open(
            socket.local_addr().unwrap(),
            [0; 32],
            sample(),
            ServerOptions::default()
        )
        .is_err()
    );
    assert!(
        LanHost::open(
            "0.0.0.0:0".parse().unwrap(),
            [0; 32],
            sample(),
            ServerOptions::default()
        )
        .is_err()
    );
}
#[test]
fn slow_guest_coalesces_state_without_unbounded_tail() {
    let build = build_hash(b"fixture");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        ServerOptions::default(),
    )
    .unwrap();
    let mut c = LanClient::connect(host.invite().clone(), build, ClientOptions::default()).unwrap();
    until(&mut host, &mut c, |c| c.state().is_some());
    let mut next = sample();
    for i in 61..500 {
        next.tick = i;
        next.actors.get_mut("player").unwrap().pose[0] = i as f32;
        host.publish(next.clone()).unwrap();
        host.poll();
    }
    until(&mut host, &mut c, |c| c.state() == Some(&next));
}

#[test]
fn plugin_regions_larger_than_a_frame_stream_in_pieces_under_loss() {
    use blockloom_net::game::{MAX_FRAME, Region};
    let build = build_hash(b"trusted fixture");
    let impairment = Impairment {
        loss: 0.05,
        delay: Duration::from_millis(5),
        ..Default::default()
    };
    let mut initial = sample();
    // Eight 300 KiB sections: about two and a half frames' worth.
    for i in 0..8u8 {
        initial.regions.insert(
            format!("com.example.voxel/section/{i}"),
            Region {
                revision: 1,
                data: vec![i; 300 * 1024].into(),
            },
        );
    }
    let total: usize = initial.regions.values().map(|r| r.data.len()).sum();
    assert!(total > 2 * MAX_FRAME);
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        initial.clone(),
        ServerOptions {
            impairment,
            ..Default::default()
        },
    )
    .unwrap();
    let invite = Invite::decode(&host.invite().encode()).unwrap();
    let mut c = LanClient::connect(
        invite,
        build,
        ClientOptions {
            impairment,
            ..Default::default()
        },
    )
    .unwrap();
    until(&mut host, &mut c, |c| c.state() == Some(&initial));
    assert!(c.sequence() >= 3, "sent in {} frames", c.sequence());

    // One section changes and one goes: only those travel.
    let mut next = initial.clone();
    next.tick += 1;
    next.regions
        .get_mut("com.example.voxel/section/2")
        .unwrap()
        .revision = 2;
    next.regions
        .get_mut("com.example.voxel/section/2")
        .unwrap()
        .data = vec![9; 10].into();
    next.regions.remove("com.example.voxel/section/5");
    let before = c.sequence();
    host.publish(next.clone()).unwrap();
    until(&mut host, &mut c, |c| c.state() == Some(&next));
    assert_eq!(c.sequence(), before + 1);
}

#[test]
fn a_region_too_big_for_any_frame_is_refused() {
    use blockloom_net::game::{MAX_REGION, Region};
    let mut state = sample();
    state.regions.insert(
        "p/k".into(),
        Region {
            revision: 1,
            data: vec![0; MAX_REGION + 1].into(),
        },
    );
    assert!(
        LanHost::open(
            "127.0.0.1:0".parse().unwrap(),
            build_hash(b"x"),
            state,
            ServerOptions::default()
        )
        .is_err()
    );
}

#[test]
fn pausing_joins_blocks_new_admissions_and_preserves_the_existing_session() {
    let build = build_hash(b"lock room");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        Default::default(),
    )
    .unwrap();
    let code = host_invite(&host);
    let join =
        || LanClient::connect(Invite::decode(&code).unwrap(), build, Default::default()).unwrap();
    let mut first = join();
    until(&mut host, &mut first, |c| c.state().is_some());
    let mut blocked = join();
    host.set_locked(true);
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        host.poll();
        first.poll().unwrap();
        if let Err(reason) = blocked.poll() {
            assert!(reason.contains("Joins paused"), "{reason}");
            break;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(host.take_seat_changes(), [SeatChange::Joined(1)]);
    host.set_locked(false);
    let mut retry = join();
    until(&mut host, &mut retry, |c| c.state().is_some());
    assert_eq!(first.seat(), Some(1));
    assert_eq!(retry.seat(), Some(2));
    assert_eq!(host.guests().len(), 2);
}

#[test]
fn two_guests_take_their_own_seats_and_send_their_own_input() {
    let build = build_hash(b"trusted fixture");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        Default::default(),
    )
    .unwrap();
    let code = host_invite(&host);
    let invite = || Invite::decode(&code).unwrap();
    let mut a = LanClient::connect(invite(), build, Default::default()).unwrap();
    let mut b = LanClient::connect(invite(), build, Default::default()).unwrap();
    let end = Instant::now() + Duration::from_secs(8);
    while a.seat().is_none() || b.seat().is_none() || a.state().is_none() || b.state().is_none() {
        host.poll();
        a.poll().unwrap();
        b.poll().unwrap();
        assert!(Instant::now() < end, "guests never seated");
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut seats = vec![a.seat().unwrap(), b.seat().unwrap()];
    seats.sort();
    assert_eq!(seats, [1, 2]);
    let mut joined = host.take_seat_changes();
    joined.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(joined, [SeatChange::Joined(1), SeatChange::Joined(2)]);

    let jump = BTreeMap::from([(
        "Jump".to_string(),
        ActionInput {
            held: true,
            value: 1.0,
            vector: [1.0, 0.0],
        },
    )]);
    let walk = BTreeMap::from([(
        "Move".to_string(),
        ActionInput {
            held: true,
            value: 1.0,
            vector: [0.0, -1.0],
        },
    )]);
    let look = ViewInput {
        yaw: Some(1.5),
        facing: None,
    };
    a.send_input(
        1,
        InputSample {
            actions: jump.clone(),
            view: look,
            ..Default::default()
        },
    )
    .unwrap();
    b.send_input(
        1,
        InputSample {
            actions: walk.clone(),
            view: ViewInput::default(),
            ..Default::default()
        },
    )
    .unwrap();
    let (sa, sb) = (a.seat().unwrap(), b.seat().unwrap());
    let end = Instant::now() + Duration::from_secs(8);
    while host.input(sa) != Some(&jump)
        || host.input(sb) != Some(&walk)
        || host.view(sa) != Some(look)
    {
        host.poll();
        host.step_input(sa);
        host.step_input(sb);
        a.poll().unwrap();
        b.poll().unwrap();
        assert!(Instant::now() < end, "input never arrived");
        std::thread::sleep(Duration::from_millis(1));
    }

    // A baseline goes only to the intended seat. Live effects reach both.
    host.catch_up_seat(sa, b"[0]").unwrap();
    host.publish_effects(7, b"[1]").unwrap();
    host.publish_effects(8, b"[2]").unwrap();
    let end = Instant::now() + Duration::from_secs(8);
    let (mut ga, mut gb) = (Vec::new(), Vec::new());
    while ga.len() < 3 || gb.len() < 2 {
        host.poll();
        a.poll().unwrap();
        b.poll().unwrap();
        ga.extend(a.take_effects());
        gb.extend(b.take_effects());
        assert!(Instant::now() < end, "effects never arrived");
        std::thread::sleep(Duration::from_millis(1));
    }
    let want = vec![(7, b"[1]".to_vec()), (8, b"[2]".to_vec())];
    assert_eq!(ga.remove(0), (sample().tick, b"[0]".to_vec()));
    assert_eq!((ga, gb), (want.clone(), want));

    // A leaving guest frees its seat, and the next one takes the lowest free.
    let gone = a.seat().unwrap();
    drop(a);
    let id = host
        .seats()
        .into_iter()
        .find(|(_, s)| *s == gone)
        .unwrap()
        .0;
    host.kick(id);
    assert_eq!(host.take_seat_changes(), [SeatChange::Left(gone)]);
    assert!(host.input(gone).is_none());
    let mut c = LanClient::connect(invite(), build, Default::default()).unwrap();
    until(&mut host, &mut c, |c| {
        c.seat().is_some() && c.state().is_some()
    });
    assert_eq!(c.seat(), Some(gone));
}

#[test]
fn a_scene_change_drops_held_queued_and_in_flight_input() {
    let build = build_hash(b"Two rooms");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        Default::default(),
    )
    .unwrap();
    let mut client = LanClient::connect(host.invite().clone(), build, Default::default()).unwrap();
    until(&mut host, &mut client, |c| c.state().is_some());
    let seat = client.seat().unwrap();
    let jump = InputSample {
        actions: BTreeMap::from([(
            "Jump".into(),
            ActionInput {
                held: true,
                ..Default::default()
            },
        )]),
        view: ViewInput {
            yaw: Some(1.5),
            ..Default::default()
        },
        headset: vec![42; 120],
    };
    let receive = |host: &mut LanHost, client: &mut LanClient| {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            client.poll().unwrap();
            host.poll();
            let taken = host.step_input(seat);
            if !taken.is_empty() {
                return taken;
            }
            assert!(Instant::now() < deadline, "No input for the new scene");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    client.send_input(1, jump.clone()).unwrap();
    assert_eq!(receive(&mut host, &mut client), std::slice::from_ref(&jump));
    assert_eq!(host.headset(seat), &jump.headset);
    client.send_input(2, jump.clone()).unwrap();
    client.poll().unwrap();
    host.poll();
    let mut next = sample();
    next.scene = "Second".into();
    next.epoch += 1;
    next.tick = 1;
    host.publish(next).unwrap();
    // The client hasn't heard about the switch yet.
    client.send_input(3, jump).unwrap();
    until(&mut host, &mut client, |c| c.state().unwrap().epoch == 2);
    assert_eq!(host.input_tick(seat), 0);
    assert!(host.input(seat).unwrap().is_empty());
    assert_eq!(host.view(seat), Some(ViewInput::default()));
    assert!(host.headset(seat).is_empty());
    assert!(host.step_input(seat).is_empty());
    client.send_input(4, InputSample::default()).unwrap();
    assert_eq!(receive(&mut host, &mut client), [InputSample::default()]);
    assert_eq!(host.input_tick(seat), 4);
}

#[test]
fn closing_a_game_frees_the_only_seat_without_a_kick_or_idle_timeout() {
    let build = build_hash(b"closing guest");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        ServerOptions {
            max_peers: 1,
            ..Default::default()
        },
    )
    .unwrap();
    let join = |host: &mut LanHost| {
        let mut guest =
            LanClient::connect(host.invite().clone(), build, Default::default()).unwrap();
        until(host, &mut guest, |c| {
            c.seat().is_some() && c.state().is_some()
        });
        assert_eq!(guest.seat(), Some(1));
        assert_eq!(host.take_seat_changes(), [SeatChange::Joined(1)]);
        guest
    };
    drop(join(&mut host));
    let end = Instant::now() + Duration::from_secs(2);
    while !host.seats().is_empty() {
        host.poll();
        assert!(Instant::now() < end, "normal close kept a seat");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.take_seat_changes(), [SeatChange::Left(1)]);
    let _again = join(&mut host);
}

#[test]
fn malformed_input_is_refused_before_it_is_sent() {
    let build = build_hash(b"trusted fixture");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        Default::default(),
    )
    .unwrap();
    let mut c = LanClient::connect(
        Invite::decode(&host_invite(&host)).unwrap(),
        build,
        Default::default(),
    )
    .unwrap();
    until(&mut host, &mut c, |c| c.seat().is_some());
    let bad = |a: ActionInput| InputSample {
        actions: BTreeMap::from([("Jump".to_string(), a)]),
        view: ViewInput::default(),
        ..Default::default()
    };
    assert!(
        c.send_input(
            1,
            bad(ActionInput {
                value: f32::NAN,
                ..Default::default()
            })
        )
        .is_err()
    );
    assert!(
        c.send_input(
            1,
            bad(ActionInput {
                value: 1e9,
                ..Default::default()
            })
        )
        .is_err()
    );
    let long = BTreeMap::from([("x".repeat(65), ActionInput::default())]);
    let only = |actions| InputSample {
        actions,
        view: ViewInput::default(),
        ..Default::default()
    };
    assert!(c.send_input(1, only(long)).is_err());
    let many: BTreeMap<_, _> = (0..65)
        .map(|i| (format!("a{i}"), ActionInput::default()))
        .collect();
    assert!(c.send_input(1, only(many)).is_err());
    let spin = InputSample {
        actions: BTreeMap::new(),
        view: ViewInput {
            yaw: Some(f32::INFINITY),
            facing: None,
        },
        ..Default::default()
    };
    assert!(c.send_input(1, spin).is_err());
    assert!(c.send_input(0, InputSample::default()).is_err());
    send_one(&mut host, &mut c, 1, &InputSample::default());
    // No refused action may reappear in the next frame's history.
    let mut oversized = bad(ActionInput {
        held: true,
        ..Default::default()
    });
    oversized.headset = vec![42; blockloom_net::game::MAX_HEADSET + 1];
    assert!(c.send_input(2, oversized).is_err());
    send_one(&mut host, &mut c, 3, &InputSample::default());
}

/// Each guest tick reaches the host once and in order over lossy
/// datagrams, so a one-tick tap survives, and the host reports which tick
/// it applied.
#[test]
fn every_input_tick_survives_a_lossy_link() {
    let build = build_hash(b"trusted fixture");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        Default::default(),
    )
    .unwrap();
    let options = blockloom_net::ClientOptions {
        impairment: blockloom_net::Impairment {
            loss: 0.2,
            seed: 92,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut c =
        LanClient::connect(Invite::decode(&host_invite(&host)).unwrap(), build, options).unwrap();
    until(&mut host, &mut c, |c| c.seat().is_some());
    let seat = c.seat().unwrap();
    let tapped = |tick: u64| InputSample {
        actions: BTreeMap::from([(
            "Jump".to_string(),
            ActionInput {
                held: tick.is_multiple_of(7),
                ..Default::default()
            },
        )]),
        ..Default::default()
    };
    let last = 200;
    let mut applied = Vec::new();
    let end = Instant::now() + Duration::from_secs(20);
    let mut tick = 0;
    while applied.last().is_none_or(|(t, _)| *t < last) {
        if tick < last + 16 {
            tick += 1;
            c.send_input(tick, tapped(tick)).unwrap();
        }
        host.poll();
        c.poll().unwrap();
        let before = host.input_tick(seat);
        let got = host.step_input(seat);
        let after = host.input_tick(seat);
        if !got.is_empty() && before != 0 {
            assert_eq!(after - before, got.len() as u64, "a tick was skipped");
        }
        for (i, sample) in got.iter().enumerate() {
            applied.push((after + 1 - (got.len() - i) as u64, sample.clone()));
        }
        assert!(Instant::now() < end, "input never caught up");
        std::thread::sleep(Duration::from_millis(1));
    }
    let first = applied[0].0;
    assert!(first < 20, "started late at {first}");
    for (t, sample) in &applied {
        assert_eq!(*sample, tapped(*t), "tick {t}");
    }
    assert_eq!(applied.len() as u64, applied.last().unwrap().0 - first + 1);
}

fn host_invite(host: &LanHost) -> String {
    host.invite().encode()
}

#[test]
fn poses_advance_while_the_baseline_ack_is_held() {
    let build = build_hash(b"pose test");
    let mut state = sample();
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        state.clone(),
        ServerOptions::default(),
    )
    .unwrap();
    let mut guest = LanClient::connect(
        host.invite().clone(),
        build,
        ClientOptions {
            impairment: Impairment {
                delay: Duration::from_millis(250),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    until(&mut host, &mut guest, |c| c.state().is_some());
    for tick in 61..=63 {
        state.tick = tick;
        let actor = state.actors.get_mut("player").unwrap();
        actor.pose[0] = tick as f32;
        actor.pose[10] = 60.;
        host.publish(state.clone()).unwrap();
        until(&mut host, &mut guest, |c| {
            c.poses().iter().any(|b| b.tick == tick)
        });
        assert_eq!(guest.state().unwrap().tick, 60);
        assert_eq!(guest.poses()[0].actors[0].pose, state.actors["player"].pose);
    }
}

#[test]
fn dedicated_hosts_assign_the_first_seat_and_release_it_on_leave() {
    let build = build_hash(b"dedicated");
    let mut host = LanHost::dedicated(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        Default::default(),
    )
    .unwrap();
    let mut client = LanClient::connect(host.invite().clone(), build, Default::default()).unwrap();
    until(&mut host, &mut client, |c| c.state().is_some());
    assert_eq!(client.seat(), Some(0));
    assert_eq!(host.take_seat_changes(), [SeatChange::Joined(0)]);
    let mut state = sample();
    state.tick += 1;
    state.seats.insert(0, Default::default());
    host.publish(state.clone()).unwrap();
    until(&mut host, &mut client, |c| c.state() == Some(&state));
    client.leave();
    let until_closed = Instant::now() + Duration::from_secs(3);
    while !host.guests().is_empty() {
        host.poll();
        let _ = client.poll();
        assert!(
            Instant::now() < until_closed,
            "Disconnected guest kept its seat"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.take_seat_changes(), [SeatChange::Left(0)]);
    let mut replacement =
        LanClient::connect(host.invite().clone(), build, Default::default()).unwrap();
    until(&mut host, &mut replacement, |c| c.seat().is_some());
    assert_eq!(replacement.seat(), Some(0));
}
#[test]
fn invites_require_a_specific_unicast_endpoint() {
    for addr in [
        "0.0.0.0:1",
        "[::]:1",
        "127.0.0.1:0",
        "255.255.255.255:1",
        "224.1.1.1:77",
        "[ff02::1]:1",
        "[::ffff:224.1.1.1]:2",
    ] {
        let field = "ab".repeat(32);
        assert!(
            Invite::decode(&format!("blockloom-lan/1|{addr}|{field}|{field}|{field}")).is_err(),
            "{addr}"
        );
    }
}

fn silent_seat() -> (LanHost, LanClient, InputSample) {
    let build = build_hash(b"input gap");
    let mut host = LanHost::open(
        "127.0.0.1:0".parse().unwrap(),
        build,
        sample(),
        Default::default(),
    )
    .unwrap();
    let mut client = LanClient::connect(host.invite().clone(), build, Default::default()).unwrap();
    until(&mut host, &mut client, |c| c.state().is_some());
    let down = ActionInput {
        held: true,
        value: 1.,
        vector: [1., 0.],
    };
    let held = InputSample {
        actions: BTreeMap::from([("Jump".into(), down), ("Move".into(), down)]),
        view: ViewInput {
            yaw: Some(1.5),
            facing: None,
        },
        headset: vec![42; 120],
    };
    send_one(&mut host, &mut client, 1, &held);
    assert_eq!(host.input(1), Some(&held.actions));
    for _ in 0..127 {
        assert!(host.step_input(1).is_empty());
    }
    (host, client, held)
}

fn send_one(host: &mut LanHost, client: &mut LanClient, tick: u64, input: &InputSample) {
    client.send_input(tick, input.clone()).unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    while host.input_tick(1) != tick {
        client.poll().unwrap();
        host.poll();
        if !host.step_input(1).is_empty() {
            assert_eq!(host.input_tick(1), tick);
        }
        assert!(
            Instant::now() < end,
            "host stuck at {} before {tick}",
            host.input_tick(1)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn silent_input_stops_held_controls_without_advancing_the_ack() {
    let (host, _client, _) = silent_seat();
    assert_eq!(host.input_continuity(1), Some(InputContinuity::Expired));
    assert_eq!(host.input_tick(1), 1);
    assert!(host.input(1).unwrap().is_empty());
    assert_eq!(host.view(1), Some(ViewInput::default()));
    assert!(host.headset(1).is_empty());
}

#[test]
fn silent_input_recovers_past_the_window_without_repeating_a_press() {
    let (mut host, mut client, mut held) = silent_seat();
    send_one(&mut host, &mut client, 129, &held);
    for action in ["Move", "Jump"] {
        assert_eq!(host.input(1).unwrap()[action], ActionInput::default());
    }
    send_one(&mut host, &mut client, 130, &held);
    let jump = held.actions.remove("Jump").unwrap();
    send_one(&mut host, &mut client, 131, &held);
    held.actions.insert("Jump".into(), jump);
    send_one(&mut host, &mut client, 132, &held);
    assert_eq!(host.input_continuity(1), Some(InputContinuity::Rearming));
    assert_eq!(host.input(1).unwrap()["Jump"], jump);
    assert_eq!(host.input(1).unwrap()["Move"], ActionInput::default());
    send_one(&mut host, &mut client, 133, &InputSample::default());
    send_one(&mut host, &mut client, 134, &held);
    assert_eq!(host.input_continuity(1), Some(InputContinuity::Live));
    assert_eq!(host.input(1), Some(&held.actions));
}

#[test]
fn silent_input_cannot_carry_over_to_a_replacement() {
    let (mut host, mut client, held) = silent_seat();
    send_one(&mut host, &mut client, 129, &held);
    assert_eq!(host.input_continuity(1), Some(InputContinuity::Rearming));
    client.send_input(130, held.clone()).unwrap();
    client.poll().unwrap();
    host.kick(host.guests()[0]);
    assert_eq!(host.input_continuity(1), None);
    let mut replacement = LanClient::connect(
        host.invite().clone(),
        build_hash(b"input gap"),
        Default::default(),
    )
    .unwrap();
    until(&mut host, &mut replacement, |c| c.state().is_some());
    assert_eq!(replacement.seat(), Some(1));
    assert_eq!(host.input_continuity(1), Some(InputContinuity::Live));
    assert_eq!(host.input_tick(1), 0);
    assert!(host.step_input(1).is_empty());
    send_one(&mut host, &mut replacement, 1, &held);
    assert_eq!(host.input(1), Some(&held.actions));
}

#[test]
fn silent_input_rebases_once_after_a_stream_backlog() {
    let (mut host, mut guest, _) = silent_seat();
    let id = host.guests()[0];
    // Make the client use the stream so a later snapshot ACK fences this batch.
    let mut released = InputSample::default();
    for i in 0..24 {
        released
            .actions
            .insert(format!("{i:050}"), ActionInput::default());
    }
    released
        .actions
        .insert("Jump".into(), ActionInput::default());
    for t in 122..=136 {
        guest.send_input(t, released.clone()).unwrap();
    }
    let mut marker = sample();
    marker.tick += 1;
    host.publish(marker.clone()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while guest.state() != Some(&marker) || host.snapshot_flight(id).is_some() {
        host.poll();
        guest.poll().unwrap();
        assert!(Instant::now() < deadline, "stream did not drain");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(host.input_tick(1), 1);
    assert_eq!(host.step_input(1), [released]);
    assert_eq!(host.input_tick(1), 136);
    assert_eq!(host.input_continuity(1), Some(InputContinuity::Live));
    assert!(host.step_input(1).is_empty());
}
