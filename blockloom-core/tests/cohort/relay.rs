use super::*;

#[test]
fn remote_pad_release_rewinds_only_the_speculative_runner() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        let r = Rules {
            profile,
            arena: Arena::relay(),
        };
        let mut h = host(&r);
        let mut p = player(&r, &h, 1);
        for t in 1..=15 {
            let step = p.propose(LEFT).unwrap();
            assert_eq!(h.submit(1, step), Admission::Pending);
            if t <= 8 {
                let step = command(&h, 0, RIGHT);
                h.submit(0, step);
            }
            p.receive(&[seal(&mut h)]).unwrap();
        }
        let before = h.sealed();
        assert!(r.arena.open(&before.state));
        assert_eq!(
            before.state.position,
            [Cell { x: 3, y: 5 }, Cell { x: 12, y: 5 }]
        );
        let dash = p.propose(Input { dash: true, ..LEFT }).unwrap();
        let rollback = profile == Profile::Rollback;
        assert_eq!(p.local(), rollback.then_some(Cell { x: 9, y: 5 }));
        assert_eq!(p.confirmed(), before);
        h.submit(0, command(&h, 0, LEFT));
        let close = seal(&mut h);
        assert!(p.receive(&[close]).unwrap().is_empty());
        assert!(!r.arena.open(&p.confirmed().state));
        assert_eq!(p.local(), rollback.then_some(Cell { x: 12, y: 5 }));
        assert_eq!(p.confirmed().state.dash, [0; 2]);
        assert_eq!(h.submit(1, dash), Admission::Pending);
        let received = seal(&mut h);
        assert_eq!(received.accepted[1].unwrap().observed, 15);
        assert_eq!(received.tick, 17);
        assert_eq!(
            p.receive(&[received.clone(), received]).unwrap(),
            [Effect::Dash { seat: 1 }]
        );
        assert_eq!(p.confirmed(), h.sealed());
        assert_eq!(p.confirmed().state.dash, [0, 90]);
        assert_eq!(p.confirmed().state.position[1], Cell { x: 12, y: 5 });
        assert_eq!(p.depth(), 0);
    }
}

#[test]
fn cooperative_relay_requires_both_runners_and_a_fresh_landing() {
    let mut r = Rules {
        profile: Profile::Rollback,
        arena: Arena::relay(),
    };
    r.arena.target = 3;
    let mut h = host(&r);
    let up = Input { dy: -1, ..IDLE };
    let down = Input { dy: 1, ..IDLE };
    let mut collectors = Vec::new();
    for t in 1..=350 {
        let a = match t {
            1..=8 | 58..=86 => RIGHT,
            87..=107 => up,
            _ => IDLE,
        };
        let b = match t {
            1..=43 => LEFT,
            44..=57 => up,
            108..=145 => down,
            _ => IDLE,
        };
        for (seat, input) in [a, b].into_iter().enumerate() {
            assert_eq!(
                h.submit(seat, command(&h, seat as u8, input)),
                Admission::Pending
            );
        }
        let row = seal(&mut h);
        for effect in row.effects {
            match effect {
                Effect::Collect { seat, .. } => collectors.push(seat),
                Effect::Win { seat } => {
                    assert_eq!(seat, 1);
                    assert_eq!(h.sealed().state.score, [1, 2]);
                }
                Effect::Restart => assert_eq!(h.sealed().state.round, 2),
                _ => panic!("unexpected effect {effect:?}"),
            }
        }
    }
    assert_eq!(collectors, [1, 0, 1]);
    assert_eq!(h.sealed().state.round, 2);
    assert_eq!(h.sealed().state.score, [0; 2]);
    assert_eq!(h.sealed().state.collector, None);

    // With just two markers the next star can have a player already on it.
    r.arena.rows = ["#######", "#1*.*2#", "#.==..#", "#.~~..#", "#######"]
        .map(String::from)
        .into();
    let mut h = host(&r);
    for (seat, dir) in [(0, RIGHT), (1, LEFT)] {
        h.submit(seat, command(&h, seat as u8, dir));
    }
    assert_eq!(seal(&mut h).effects.len(), 1);
    let after = h.sealed().state;
    assert!(after.position.contains(&after.star));
    for _ in 0..240 {
        assert!(seal(&mut h).effects.is_empty());
    }
    assert_eq!(h.sealed().state.score, after.score);
}

#[test]
fn failed_batch_has_no_partial_effects_or_state_and_refuses_ambiguous_cuts() {
    let r = rules(Profile::Rollback);
    let mut h = host(&r);
    let mut p = player(&r, &h, 0);
    let origin = p.confirmed();
    let dash = p
        .propose(Input {
            dash: true,
            ..RIGHT
        })
        .unwrap();
    h.submit(0, dash);
    let a = seal(&mut h);
    let b = seal(&mut h);
    let mut corrupt = b.clone();
    corrupt.state_hash[3] ^= 1;
    assert!(
        p.receive(&[a.clone(), corrupt])
            .unwrap_err()
            .contains("tick 2 differs in state")
    );
    assert_eq!(p.confirmed(), origin);
    assert_eq!(p.depth(), 1);
    assert_eq!(
        p.receive(&[a.clone(), b]).unwrap(),
        [Effect::Dash { seat: 0 }]
    );
    let mut fake = a;
    fake.effects.clear();
    assert!(p.receive(&[fake]).is_err());
    assert_eq!(p.confirmed(), h.sealed());
    let mut bad = h.baseline(0);
    bad.lease = bad.lease.next_assignment().unwrap();
    bad.checkpoint.prefix[0] ^= 1;
    assert!(p.rebase(bad).is_err());
    let mut invalid = command(&h, 1, RIGHT);
    invalid.input.dy = i8::MIN;
    assert_eq!(h.submit(1, invalid), Admission::Denied);
    let far = Command {
        sequence: 121,
        ..command(&h, 1, RIGHT)
    };
    assert_eq!(h.submit(1, far), Admission::Rebase);
    assert_eq!(seal(&mut h).accepted, [None; 2]);
}

#[test]
fn a_later_tick_cannot_rewind_command_or_effect_identity() {
    let r = rules(Profile::Rollback);
    let dash = Input {
        dash: true,
        ..RIGHT
    };
    let mut h = host(&r);
    h.fence().unwrap();
    let mut p = player(&r, &h, 0);
    let c = p.propose(dash).unwrap();
    assert_eq!(h.submit(0, c), Admission::Pending);
    assert_eq!(
        p.receive(&[seal(&mut h)]).unwrap(),
        [Effect::Dash { seat: 0 }]
    );
    let accepted = p.confirmed();
    let pending = p.propose(RIGHT).unwrap();

    // Each competing checkpoint is internally valid at a later tick of the same run.
    for (seat, action, current) in [(0, IDLE, true), (1, dash, true), (0, dash, false)] {
        let mut other = host(&r);
        if current {
            other.fence().unwrap();
        }
        let cmd = command(&other, seat, action);
        assert_eq!(other.submit(seat as usize, cmd), Admission::Pending);
        seal(&mut other);
        seal(&mut other);
        while other.lease().generation <= h.lease().generation {
            other.fence().unwrap();
        }
        let baseline = other.baseline(0);
        assert!(Replica::install(r.clone(), BUILD, baseline.clone()).is_ok());
        assert!(
            p.rebase(baseline).is_err(),
            "seat {seat}, action {action:?}, current {current}"
        );
        assert_eq!(p.confirmed(), accepted);
        assert_eq!(p.depth(), 1);
    }

    h.submit(0, pending);
    seal(&mut h);
    h.fence().unwrap();
    p.rebase(h.baseline(0)).unwrap();
    assert_eq!(p.confirmed(), h.sealed());
    assert_eq!(p.depth(), 0);
}

#[test]
fn maps_reject_unpaired_or_unreachable_objectives() {
    let mut r = Arena::relay();
    r.rows[5] = r.rows[5].replace('|', ".");
    assert!(r.validate().is_err());
    r = Arena::default();
    r.rows[1] = "#*#.....#....*..#".into();
    r.rows[2] = "##...===........#".into();
    assert!(r.validate().unwrap_err().contains("Unreachable"));
    r = Arena::relay();
    r.rows[5] = r.rows[5].replace('+', ".");
    assert!(r.validate().unwrap_err().contains("switch"));
}
