use super::*;

#[test]
fn material_pair_crosses_two_real_links_reconnects_and_reopens() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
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
                impairment: Impairment::one_way(50, 0.05, 87),
                ..default()
            };
            let link = Host::open("127.0.0.1:0".parse().unwrap(), manifest, options).unwrap();
            host::Room::open(&dir, link, rules.arena.clone(), manifest).unwrap()
        };
        let mut room = open();
        let mut players = [0, 1].map(|seat| connect(&room, &rules, manifest, seat));
        let mut games = [0, 1].map(|_| MatchView::new(&rules).unwrap());
        let mut history = BTreeMap::new();
        let mut events = [vec![], vec![]];
        let mut previews = [false; 2];
        let mut depth = 0;
        let mut bytes = 0;
        let mut renewed = false;
        let start = Instant::now();
        while games.iter().any(|g| g.confirmed.tick < 175) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "stalled at {}",
                room.tick()
            );
            let before = room.cut().state;
            room.poll().unwrap();
            let cp = room.cut();
            let s = cp.state;
            history.insert(s.tick, cp);
            if before.tick != s.tick {
                let [_, load] = before.sluice.unwrap().water();
                let next = if before.position[0] == (Cell { x: 3, y: 5 }) {
                    (load + 1).min(36)
                } else {
                    load.saturating_sub(1)
                };
                assert_eq!(s.sluice.unwrap().water(), [36 - next, next]);
                assert_eq!(rules.arena.open(&s), next >= 18);
            }
            if !renewed && games.iter().all(|g| g.confirmed.tick >= 130) {
                assert_eq!(events, [vec![true, false], vec![true, false]]);
                players[1] = connect(&room, &rules, manifest, 1);
                games[1] = MatchView::new(&rules).unwrap();
                renewed = true;
            }
            for (i, (player, view)) in players.iter_mut().zip(&mut games).enumerate() {
                view.effects.clear();
                view.input = Input {
                    dx: if i == 1 {
                        0
                    } else if view.confirmed.tick < 70 {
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
        assert!(renewed && depth <= sim::WINDOW);
        assert_eq!(previews, [profile == Profile::Rollback; 2]);
        assert_eq!(events, [vec![true, false], vec![true, false]]);
        let cp = room.cut();
        let pair = cp.state.sluice.unwrap();
        assert_eq!(pair.water(), [36, 0]);
        eprintln!(
            "Sluice {profile:?} tick {} wet {:?} dry {} depth {depth} queued {bytes} bytes",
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
