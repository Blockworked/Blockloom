use super::*;

fn fixture(profile: Profile, ticks: u8) -> Rules {
    Rules {
        profile,
        arena: Arena {
            sluice_ticks: ticks,
            ..Arena::relay()
        },
    }
}

#[test]
fn old_instant_pad_projects_do_not_pick_up_a_new_setting() {
    let saved = serde_json::to_value(Arena::relay()).unwrap();
    assert!(saved.get("sluice_ticks").is_none());
    let old: Arena = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(old.sluice_ticks, 0);
    assert_eq!(serde_json::to_value(old).unwrap(), saved);
}

#[test]
fn the_artifact_and_pump_settings_are_part_of_admission() {
    let mut game = Project::starter("Pump", Mode::TwoD);
    game.actors.clear();
    game.multiplayer.enabled = true;
    let mut seen = std::collections::HashSet::new();
    for profile in [Profile::Confirmed, Profile::Rollback] {
        for ticks in [0, 1, 18, 90] {
            let rules = fixture(profile, ticks);
            game.multiplayer.cohort = Some(rules.clone());
            for binary in [BUILD, [16; 32]] {
                assert!(seen.insert(rules.manifest(&game, binary, "pump").unwrap()));
            }
            let dir = tempfile::tempdir().unwrap();
            project::save_project(&game, dir.path()).unwrap();
            let saved = project::read_project_dir(dir.path()).unwrap();
            assert_eq!(saved.multiplayer.cohort.as_ref(), Some(&rules));
            let other = fixture(profile, if ticks == 0 { 1 } else { 0 });
            let cp = host(&rules).sealed();
            assert!(Authority::restore(other.arena, BUILD, cp, cp.anchor(), []).is_err());
        }
        assert!(fixture(profile, 91).arena.validate().is_err());
        let bad = Arena {
            sluice_ticks: 1,
            ..Arena::default()
        };
        assert!(bad.validate().is_err());
    }
}

#[test]
fn later_baseline_cannot_erase_wetting_even_with_equal_input_and_effect_counters() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        let r = fixture(profile, 1);
        let mut original = host(&r);
        let mut divergent = host(&r);
        for tick in 1..=9 {
            if matches!(tick, 1 | 8) {
                original.submit(0, command(&original, 0, RIGHT));
                let input = Input {
                    dash: tick == 1,
                    ..LEFT
                };
                divergent.submit(0, command(&divergent, 0, input));
            }
            seal(&mut original);
            seal(&mut divergent);
        }
        let mut p = player(&r, &original, 1);
        let known = p.confirmed();
        assert_eq!(known.state.sluice.unwrap().first_wet(), Some(9));
        seal(&mut divergent);
        divergent.fence().unwrap();
        let competing = divergent.baseline(1);
        assert_eq!(competing.checkpoint.high, known.high);
        assert_eq!(competing.checkpoint.event_cursor, known.event_cursor);
        assert!(Replica::install(r.clone(), BUILD, competing.clone()).is_ok());
        assert!(p.rebase(competing).is_err());
        assert_eq!(p.confirmed(), known);
        seal(&mut original);
        original.fence().unwrap();
        p.rebase(original.baseline(1)).unwrap();
        assert_eq!(p.confirmed().state.sluice.unwrap().water(), [0, 2]);
    }
}

#[test]
fn returning_player_knows_the_next_pump_step_and_any_uninterrupted_run() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        for (cut, end) in [(8, 9), (9, 10), (9, 14), (9, 26), (9, 500)] {
            let r = fixture(profile, 18);
            let mut early = host(&r);
            let mut late = host(&r);
            let mut returning = None;
            for tick in 1..=end {
                for (h, second) in [(&mut early, 8), (&mut late, 9)] {
                    if tick == 1 || tick == second {
                        assert_eq!(h.submit(0, command(h, 0, RIGHT)), Admission::Pending);
                    }
                    seal(h);
                }
                if tick == cut {
                    returning = Some(player(&r, &early, 1));
                }
            }
            early.fence().unwrap();
            late.fence().unwrap();
            let mut p = returning.unwrap();
            let known = p.confirmed();
            let other = late.baseline(1);
            assert_eq!(other.checkpoint.high, known.high);
            assert_eq!(
                other.checkpoint.state.position,
                early.sealed().state.position
            );
            assert!(Replica::install(r.clone(), BUILD, other.clone()).is_ok());
            assert!(
                p.rebase(other).is_err(),
                "accepted delayed history from {cut} to {end}"
            );
            assert_eq!(p.confirmed(), known);
            p.rebase(early.baseline(1)).unwrap();
            assert_eq!(p.confirmed(), early.sealed());
            let pair = p.confirmed().state.sluice.unwrap();
            assert_eq!(pair.water()[1], (end - 8).min(36));
            assert_eq!(pair.first_wet(), (end >= 26).then_some(26));
        }
    }
}

#[test]
fn remote_release_rewinds_a_predicted_crossing_without_publishing_the_wet_edge() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        let rules = fixture(profile, 8);
        let mut h = host(&rules);
        let mut p = player(&rules, &h, 1);
        for t in 1..=14 {
            let c = p.propose(LEFT).unwrap();
            assert_eq!(h.submit(1, c), Admission::Pending);
            if t <= 8 {
                h.submit(0, command(&h, 0, RIGHT));
            }
            p.receive(&[seal(&mut h)]).unwrap();
        }
        let old = p.confirmed();
        assert_eq!(old.state.sluice.unwrap().water(), [10, 6]);
        let left = p.propose(LEFT).unwrap();
        let dash = p.propose(Input { dash: true, ..LEFT }).unwrap();
        assert_eq!(
            p.local(),
            (profile == Profile::Rollback).then_some(Cell { x: 9, y: 5 })
        );
        assert_eq!(p.confirmed(), old);
        assert_eq!(h.submit(1, dash), Admission::Pending);
        assert_eq!(h.submit(1, left), Admission::Pending);
        h.submit(0, command(&h, 0, LEFT));
        let released = seal(&mut h);
        let drained = seal(&mut h);
        assert!(p.receive(std::slice::from_ref(&drained)).is_err());
        assert_eq!(p.confirmed(), old);
        assert!(p.receive(&[released.clone(), released]).unwrap().is_empty());
        assert_eq!(
            p.local(),
            (profile == Profile::Rollback).then_some(Cell { x: 12, y: 5 })
        );
        assert_eq!(p.confirmed().state.sluice.unwrap().water(), [9, 7]);
        assert_eq!(
            p.receive(&[drained.clone(), drained]).unwrap(),
            [Effect::Dash { seat: 1 }]
        );
        assert_eq!(p.confirmed(), h.sealed());
        let pair = p.confirmed().state.sluice.unwrap();
        assert_eq!(pair.water(), [10, 6]);
        assert_eq!(pair.first_wet(), None);
        assert_eq!(pair.changed(), 0);
        assert_eq!(pair.topology(), 3);
    }
}

#[test]
fn closed_pair_matches_every_integral_cut_with_duplicates_releases_and_tail_restores() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        for n in [1, 8, 18, 90] {
            let r = fixture(profile, n);
            let mut h = host(&r);
            let mut p = player(&r, &h, 1);
            let half = u16::from(n);
            let mut water = 0u16;
            let mut changed = 0;
            let mut first = None;
            let mut prior = None;
            let mut revision = 0;
            let mut edges = 0;
            for tick in 1..=2500 {
                let fill = h.sealed().state.position[0].x == 3;
                let old = water;
                water = if fill {
                    (water + 1).min(2 * half)
                } else {
                    water.saturating_sub(1)
                };
                if prior.replace(fill) != Some(fill) {
                    revision += 1;
                }
                let wet = water >= half;
                if wet {
                    first.get_or_insert(tick);
                }
                let event = wet != (old >= half);
                if event {
                    changed = tick;
                    edges += 1;
                }
                // The runner alternates between a pad and its neighbour.
                let input = match tick % 448 {
                    1 | 8 if tick < 10 => RIGHT,
                    1 => RIGHT,
                    225 => LEFT,
                    _ => IDLE,
                };
                let cmd = command(&h, 0, input);
                assert_eq!(h.submit(0, cmd), Admission::Pending);
                if event {
                    let cp = h.sealed();
                    assert!(h.seal(|_| Err("Disk full".into())).is_err());
                    assert_eq!(h.sealed(), cp);
                }
                let row = seal(&mut h);
                assert_eq!(
                    h.submit(0, cmd),
                    Admission::Duplicate(Box::new(row.clone()))
                );
                let cp = h.sealed();
                let pair = cp.state.sluice.unwrap();
                assert_eq!(pair.water(), [2 * half - water, water]);
                assert_eq!(
                    (pair.changed(), pair.first_wet(), pair.topology()),
                    (changed, first, revision)
                );
                assert_eq!(r.arena.open(&cp.state), wet);
                assert_eq!(cp.event_cursor, edges);
                if event {
                    let mut altered = row.clone();
                    altered.effects.clear();
                    let previous = p.confirmed();
                    assert!(p.receive(&[altered]).is_err());
                    assert_eq!(p.confirmed(), previous);
                }
                let effects = p.receive(&[row.clone(), row]).unwrap();
                assert_eq!(
                    effects,
                    event
                        .then_some(Effect::Sluice { wet })
                        .into_iter()
                        .collect::<Vec<_>>()
                );
                assert_eq!(p.confirmed(), cp);
                if event || tick % 211 == 0 {
                    let (base, tail) = h.history();
                    let recovered = Authority::restore(
                        r.arena.clone(),
                        BUILD,
                        base,
                        base.anchor(),
                        tail.iter().cloned(),
                    )
                    .unwrap();
                    assert_eq!(recovered.sealed(), cp);
                }
            }
            assert!(edges >= 10);
            assert_eq!(first, Some(8 + u64::from(n)));
        }
    }
}
