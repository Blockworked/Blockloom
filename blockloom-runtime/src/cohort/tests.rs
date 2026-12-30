use super::*;
use blockloom_net::{ClientOptions, Impairment, ServerOptions};
use std::collections::BTreeMap;
mod processes;
mod receipts;
mod sluice;

fn connect(room: &host::Room, rules: &Rules, manifest: sim::Hash, i: usize) -> client::Player {
    let opts = ClientOptions {
        impairment: Impairment::one_way(50, 0.05, 34 + i as u64),
        ..default()
    };
    let guest = Guest::connect(&room.invite(i), manifest, opts).unwrap();
    client::Player::new(guest, rules.clone(), manifest)
}

#[test]
fn two_players_install_then_replay_under_loss_and_reconnect() {
    let folder = std::env::temp_dir().join(format!(
        "blockloom-match-{}",
        Project::starter("test", blockloom_core::scene::Mode::TwoD).id
    ));
    let rules = Rules {
        profile: Profile::Rollback,
        arena: Arena::default(),
    };
    let manifest = [11; 32];
    let open = || {
        let opts = ServerOptions {
            impairment: Impairment::one_way(50, 0.05, 87),
            ..default()
        };
        let link = Host::open("127.0.0.1:0".parse().unwrap(), manifest, opts).unwrap();
        host::Room::open(&folder, link, rules.arena.clone(), manifest).unwrap()
    };
    let mut room = open();
    assert!(Guest::connect(&room.invite(0), [12; 32], default()).is_err());
    let mut players = [0, 1].map(|i| connect(&room, &rules, manifest, i));
    let mut games = [0, 1].map(|_| MatchView::new(&rules).unwrap());
    let mut cuts = BTreeMap::new();
    let mut replaced = false;
    let mut predicted = false;
    let mut awards = [0; 2];
    let start = Instant::now();
    while games.iter().any(|g| g.confirmed.tick < 150) {
        assert!(
            start.elapsed() < Duration::from_secs(16),
            "stalled at {}",
            room.tick()
        );
        room.poll().unwrap();
        cuts.insert(room.tick(), room.cut());
        if !replaced && games.iter().all(|g| g.confirmed.tick > 85) {
            players[1] = connect(&room, &rules, manifest, 1);
            games[1] = MatchView::new(&rules).unwrap();
            replaced = true;
        }
        for (i, (player, game)) in players.iter_mut().zip(&mut games).enumerate() {
            game.effects.clear();
            game.input = Input {
                dx: if i == 0 { 1 } else { -1 },
                dy: 0,
                dash: false,
            };
            player.poll(game).unwrap();
            if let Some(cp) = player.cut() {
                assert_eq!(cp, cuts[&cp.state.tick]);
                assert_eq!(game.confirmed, cp.state);
                predicted |= game.local.is_some_and(|p| p != cp.state.position[i]);
            }
            awards[i] += game
                .effects
                .iter()
                .filter(|e| matches!(e, Effect::Collect { .. }))
                .count();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(replaced && predicted);
    assert_eq!(awards, [1, 1]);
    let cut = room.cut();
    assert!(cut.lease.generation > cuts[&50].lease.generation);
    assert!(cut.high.iter().all(|&n| n > 40));
    drop(room);
    drop(players);
    let restored = open();
    assert_eq!(restored.cut(), cut);
    drop(restored);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
#[ignore = "two real clients and a writing host at 60 Hz in 32 separate matches"]
fn gameplay_matrix() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        for rtt in [0, 50, 100, 200] {
            for loss in [0, 2, 5, 10] {
                gameplay(profile, rtt, loss);
            }
        }
    }
}

fn gameplay(profile: Profile, rtt: u64, loss: u64) {
    let id = Project::starter("test", blockloom_core::scene::Mode::TwoD).id;
    let folder = std::env::temp_dir().join(format!("blockloom-play-{id}"));
    let rules = Rules {
        profile,
        arena: Arena {
            target: 1,
            ..default()
        },
    };
    let manifest = [64; 32];
    let impair = |seed| Impairment::one_way(rtt, loss as f64 / 100., seed);
    let link = Host::open(
        "127.0.0.1:0".parse().unwrap(),
        manifest,
        ServerOptions {
            impairment: impair(240),
            ..default()
        },
    )
    .unwrap();
    let mut room = host::Room::open(&folder, link, rules.arena.clone(), manifest).unwrap();
    let mut players = [0, 1].map(|i| {
        let guest = Guest::connect(
            &room.invite(i),
            manifest,
            ClientOptions {
                impairment: impair(942 + i as u64),
                ..default()
            },
        )
        .unwrap();
        client::Player::new(guest, rules.clone(), manifest)
    });
    let mut games = [0, 1].map(|_| MatchView::new(&rules).unwrap());
    let mut cuts = BTreeMap::new();
    let mut last_cue = [0; 2];
    let mut previews = [false; 2];
    let (mut depth, mut lag, mut queued) = (0, 0, 0);
    let (mut seal_times, mut receive_times) = (Vec::new(), Vec::new());
    let start = Instant::now();
    while games.iter().any(|g| g.confirmed.tick < 120) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{profile:?} {rtt}/{loss} stalled at {}",
            room.tick()
        );
        let pre = room.tick();
        let now = Instant::now();
        room.poll().unwrap();
        if room.tick() != pre {
            seal_times.push(now.elapsed());
        }
        cuts.insert(room.tick(), room.cut());
        for (i, (player, game)) in players.iter_mut().zip(&mut games).enumerate() {
            game.effects.clear();
            game.input = Input {
                dx: if i == 0 { 1 } else { -1 },
                dy: 0,
                dash: false,
            };
            let old = game.confirmed.tick;
            let now = Instant::now();
            player.poll(game).unwrap();
            if old != game.confirmed.tick {
                receive_times.push(now.elapsed());
            }
            if let Some(cp) = player.cut() {
                assert_eq!(cp, cuts[&cp.state.tick]);
                assert_eq!(cp.state, game.confirmed);
                assert!(cp.state.tick >= old);
                assert_eq!(cp.event_cursor, last_cue[i] + game.effects.len() as u64);
                last_cue[i] = cp.event_cursor;
                previews[i] |= game.local.is_some();
                lag = lag.max(room.tick() - cp.state.tick);
            }
            let (pending, stats) = player.diagnostics();
            depth = depth.max(pending);
            queued = queued
                .max(stats.queued_stream_bytes)
                .max(room.stats(i).map_or(0, |s| s.queued_stream_bytes));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let p99_us = |mut times: Vec<Duration>| {
        times.sort();
        times[(times.len() * 99).div_ceil(100) - 1].as_micros()
    };
    let bytes = [0, 1].map(|i| {
        (
            room.stats(i).unwrap().sent_bytes,
            players[i].diagnostics().1.sent_bytes,
        )
    });
    eprintln!(
        "play {profile:?} rtt={rtt} loss={loss} elapsed_ms={} host_ticks={} depth={depth} lag={lag} queued={queued} host_p99_us={} client_p99_us={} bytes={bytes:?}",
        start.elapsed().as_millis(),
        room.tick(),
        p99_us(seal_times),
        p99_us(receive_times)
    );
    assert_eq!(
        last_cue, [2; 2],
        "{profile:?} {rtt}/{loss} missing collection or win"
    );
    assert_eq!(previews, [profile == Profile::Rollback; 2]);
    assert!(depth <= sim::WINDOW);
    let cut = room.cut();
    drop(players);
    drop(room);
    assert_eq!(store::verify(&folder, rules.arena, manifest).unwrap(), cut);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn compact_envelopes_bound_even_full_counters_and_reject_trailing_bytes() {
    let lease = sim::Lease {
        term: u64::MAX,
        generation: u64::MAX,
    };
    let command = |seat| sim::Command {
        run: [255; 16],
        seat,
        sequence: u64::MAX,
        observed: u64::MAX,
        input: Input {
            dx: -1,
            dy: 0,
            dash: true,
        },
        lease,
    };
    let packet = encode(&Request::Move(command(0))).unwrap();
    assert!(packet.len() < 80);
    assert!(matches!(decode(&packet),Ok(Request::Move(c)) if c==command(0)));
    for n in 0..packet.len() {
        assert!(decode::<Request>(&packet[..n]).is_err());
    }
    let mut trailing = packet;
    trailing.push(0);
    assert!(decode::<Request>(&trailing).is_err());
    assert!(decode::<Reply>(&[0; PACKET + 1]).is_err());
    // Each runner can be swept, dash and cross on each substep, plus one award and win.
    let row = sim::Receipt {
        run: [255; 16],
        lease,
        tick: u64::MAX,
        accepted: [Some(command(0)), Some(command(1))],
        events_before: u64::MAX,
        effects: vec![
            Effect::Cross {
                seat: 0,
                from: default(),
                to: default()
            };
            12
        ],
        state_hash: [255; 32],
        prefix: [255; 32],
    };
    let bytes = encode(&Reply::Tick(row.clone())).unwrap();
    assert!(matches!(decode(&bytes),Ok(Reply::Tick(other)) if row==other));
    let mut cp = sim::Checkpoint::new(&Arena::default(), [255; 32], [255; 16]).unwrap();
    cp.high = [u64::MAX; 2];
    cp.lease = lease;
    cp.state.tick = u64::MAX;
    cp.event_cursor = u64::MAX;
    let bytes = encode(&Reply::Install(sim::Baseline {
        seat: 1,
        lease,
        anchor: cp.anchor(),
        checkpoint: cp,
    }))
    .unwrap();
    assert!(matches!(decode(&bytes),Ok(Reply::Install(b)) if b.checkpoint==cp));
    let mut extended = serde_json::to_value(cp).unwrap();
    extended["state"]["sluice"] = serde_json::json!({
        "water":[180, 180], "filling":true, "topology":u64::MAX,
        "first_wet":u64::MAX, "changed":u64::MAX
    });
    let cp: sim::Checkpoint = serde_json::from_value(extended).unwrap();
    let bytes = encode(&Reply::Install(sim::Baseline {
        seat: 1,
        lease,
        anchor: cp.anchor(),
        checkpoint: cp,
    }))
    .unwrap();
    assert!(matches!(decode(&bytes),Ok(Reply::Install(b)) if b.checkpoint==cp));
    let mut larger = row;
    larger.effects.push(Effect::Sluice { wet: true });
    let bytes = encode(&Reply::Tick(larger.clone())).unwrap();
    assert!(matches!(decode(&bytes),Ok(Reply::Tick(other)) if larger==other));
}
