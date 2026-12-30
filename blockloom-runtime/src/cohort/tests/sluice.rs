use super::*;

#[test]
fn material_pair_crosses_two_real_links_reconnects_and_reopens() {
    pair_matches(50, 5, false);
}

#[test]
#[ignore = "32 two-client matches with a wet host restart over real loopback links"]
fn wet_restart_matrix() {
    for rtt in [0, 50, 100, 200] {
        for loss in [0, 2, 5, 10] {
            pair_matches(rtt, loss, true);
        }
    }
}

fn pair_matches(rtt: u64, loss: u64, restart_wet: bool) {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        let impair = |seed| Impairment::one_way(rtt, loss as f64 / 100., seed);
        let mut game = Project::starter("Sluice", blockloom_core::scene::Mode::TwoD);
        game.actors.clear();
        let mut arena = Arena {
            sluice_ticks: 18,
            ..Arena::relay()
        };
        // A stop at the pad makes the hold independent of packet timing.
        arena.rows[5].replace_range(4..5, "#");
        let rules = Rules { profile, arena };
        game.multiplayer.enabled = true;
        game.multiplayer.cohort = Some(rules.clone());
        let manifest = rules.manifest(&game, [9; 32], "pair-test").unwrap();
        let dir = std::env::temp_dir().join(format!("blockloom-pump-{}", game.id));
        let open = || {
            let options = ServerOptions {
                impairment: impair(87),
                ..default()
            };
            let link = Host::open("127.0.0.1:0".parse().unwrap(), manifest, options).unwrap();
            host::Room::open(&dir, link, rules.arena.clone(), manifest).unwrap()
        };
        let join = |room: &host::Room, seat: usize| {
            let options = ClientOptions {
                impairment: impair(34 + seat as u64),
                ..default()
            };
            let guest = Guest::connect(&room.invite(seat), manifest, options).unwrap();
            client::Player::new(guest, rules.clone(), manifest)
        };
        let mut room = open();
        let mut players = [0, 1].map(|seat| join(&room, seat));
        let mut games = [0, 1].map(|_| MatchView::new(&rules).unwrap());
        let mut history = BTreeMap::new();
        let mut events = [vec![], vec![]];
        let mut previews = [false; 2];
        let mut depth = 0;
        let mut bytes = 0;
        let mut renewed = None;
        let mut stop = 175;
        let mut direction = None;
        let (mut revision, mut water, mut first, mut changed) = (0, 0u16, None, 0);
        let start = Instant::now();
        while games.iter().any(|g| g.confirmed.tick < stop) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{profile:?} {rtt} ms {loss}% loss stalled at {}",
                room.tick()
            );
            let before = room.cut().state;
            room.poll().unwrap();
            let cp = room.cut();
            let s = cp.state;
            history.insert(s.tick, cp);
            if before.tick != s.tick {
                let filling = before.position[0] == (Cell { x: 3, y: 5 });
                revision += u64::from(direction.replace(filling) != Some(filling));
                let prior = water >= 18;
                water = if filling {
                    (water + 1).min(36)
                } else {
                    water.saturating_sub(1)
                };
                let wet = water >= 18;
                if wet != prior {
                    changed = s.tick;
                    first.get_or_insert(s.tick);
                }
                let pair = s.sluice.unwrap();
                assert_eq!(pair.water(), [36 - water, water]);
                assert_eq!(pair.topology(), revision);
                assert_eq!((pair.first_wet(), pair.changed()), (first, changed));
                assert_eq!(rules.arena.open(&s), wet);
                let mut edges = room
                    .latest()
                    .effects
                    .iter()
                    .filter(|e| matches!(e, Effect::Sluice { .. }));
                assert_eq!(
                    edges.next().copied(),
                    (wet != prior).then_some(Effect::Sluice { wet })
                );
                assert_eq!(edges.next(), None);
            }
            if restart_wet && renewed.is_none() && events.iter().all(|e| e == &[true]) {
                assert!(rules.arena.open(&s));
                drop(players);
                drop(room);
                room = open();
                assert_eq!(room.cut(), cp);
                players = [0, 1].map(|seat| join(&room, seat));
                games = [0, 1].map(|_| MatchView::new(&rules).unwrap());
                renewed = Some(s.tick);
                stop = stop.max(s.tick + 90);
            } else if !restart_wet
                && renewed.is_none()
                && games.iter().all(|g| g.confirmed.tick >= 130)
            {
                assert_eq!(events, [vec![true, false], vec![true, false]]);
                players[1] = join(&room, 1);
                games[1] = MatchView::new(&rules).unwrap();
                renewed = Some(s.tick);
            }
            for (i, (player, view)) in players.iter_mut().zip(&mut games).enumerate() {
                view.effects.clear();
                let filling = if restart_wet {
                    renewed.is_none()
                } else {
                    view.confirmed.tick < 70
                };
                view.input = Input {
                    dx: if i == 1 {
                        0
                    } else if filling {
                        1
                    } else {
                        -1
                    },
                    ..default()
                };
                player.poll(view).unwrap();
                if let Some(cut) = player.cut() {
                    assert_eq!(cut, history[&cut.state.tick]);
                    assert_eq!(view.confirmed, cut.state);
                    previews[i] |= view.local.is_some();
                }
                for &e in &view.effects {
                    if let Effect::Sluice { wet } = e {
                        events[i].push(wet);
                    }
                }
                let (queued, stats) = player.diagnostics();
                depth = depth.max(queued);
                bytes = bytes
                    .max(stats.queued_stream_bytes)
                    .max(room.stats(i).map_or(0, |s| s.queued_stream_bytes));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(renewed.is_some() && depth <= sim::WINDOW);
        assert_eq!(previews, [profile == Profile::Rollback; 2]);
        assert_eq!(events, [vec![true, false], vec![true, false]]);
        let cp = room.cut();
        let pair = cp.state.sluice.unwrap();
        assert_eq!(pair.water(), [36, 0]);
        eprintln!(
            "Sluice {profile:?} tick {} wet {:?} dry {} depth {depth} queued {bytes} bytes rtt={rtt} loss={loss} restart_wet={restart_wet} renewed={renewed:?}",
            cp.state.tick,
            pair.first_wet(),
            pair.changed()
        );
        drop(players);
        drop(room);
        let reopened = open();
        assert_eq!(reopened.cut(), cp);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
