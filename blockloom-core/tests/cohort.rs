use blockloom_core::{
    multiplayer::cohort::*,
    project::{self, Project},
    scene::Mode,
    wire,
};
use std::time::Instant;

const BUILD: Hash = [17; 32];
const RUN: Run = [18; 16];
const RIGHT: Input = Input {
    dx: 1,
    dy: 0,
    dash: false,
};
const LEFT: Input = Input {
    dx: -1,
    dy: 0,
    dash: false,
};
const IDLE: Input = Input {
    dx: 0,
    dy: 0,
    dash: false,
};

fn rules(profile: Profile) -> Rules {
    Rules {
        profile,
        arena: Arena::default(),
    }
}
fn host(r: &Rules) -> Authority {
    let cp = Checkpoint::new(&r.arena, BUILD, RUN).unwrap();
    Authority::restore(r.arena.clone(), BUILD, cp, cp.anchor(), []).unwrap()
}
fn player(r: &Rules, h: &Authority, seat: u8) -> Replica {
    Replica::install(r.clone(), BUILD, h.baseline(seat)).unwrap()
}
fn command(h: &Authority, seat: u8, input: Input) -> Command {
    let cp = h.sealed();
    Command {
        run: cp.run,
        lease: h.lease(),
        seat,
        observed: cp.state.tick,
        sequence: cp.high[seat as usize] + 1,
        input,
    }
}
fn seal(h: &mut Authority) -> Receipt {
    h.seal(|_| Ok(())).unwrap().clone()
}

#[test]
fn project_profile_and_exact_artifact_admission() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::starter("Ferry", Mode::TwoD);
    p.multiplayer.enabled = true;
    assert!(
        serde_json::to_value(&p).unwrap()["multiplayer"]
            .get("cohort")
            .is_none()
    );
    let mut r = rules(Profile::Confirmed);
    assert!(r.validate_project(&p).is_err());
    p.actors.clear();
    let mut manifests = Vec::new();
    for profile in [Profile::Confirmed, Profile::Rollback] {
        r.profile = profile;
        p.multiplayer.cohort = Some(r.clone());
        project::save_project(&p, dir.path()).unwrap();
        let restored = project::read_project_dir(dir.path()).unwrap();
        let copy: Project = wire::from_wire(wire::to_wire(&restored).unwrap()).unwrap();
        assert_eq!(copy.multiplayer, p.multiplayer);
        let manifest = r.manifest(&copy, BUILD, "assets").unwrap();
        assert_eq!(manifest, r.manifest(&p, BUILD, "assets").unwrap());
        assert_ne!(manifest, r.manifest(&copy, [0; 32], "assets").unwrap());
        assert_ne!(manifest, r.manifest(&copy, BUILD, "changed").unwrap());
        assert!(blockloom_core::pack::validate_native_physics(&copy).is_err());
        let bad =
            serde_json::json!({"enabled":true,"cohort":{"profile":"Whatever","arena":r.arena}});
        assert!(
            serde_json::from_value::<blockloom_core::multiplayer::MultiplayerSettings>(bad)
                .is_err()
        );
        manifests.push(manifest);
    }
    assert_ne!(manifests[0], manifests[1]);
    p.scenes[0].world.fixed_rate = 59.0;
    assert!(r.validate_project(&p).is_err());
    let mut bad = r.arena;
    bad.gate_period = 0;
    assert!(Checkpoint::new(&bad, BUILD, RUN).is_err());
}

#[test]
fn application_order_delay_loss_conflict_reorder_and_stale_writers() {
    let r = rules(Profile::Rollback);
    let mut h = host(&r);
    let mut p = player(&r, &h, 0);
    let mut q = player(&r, &h, 1);
    let lost = p.propose(LEFT).unwrap();
    let slow = p.propose(RIGHT).unwrap();
    let first = p
        .propose(Input {
            dash: true,
            ..RIGHT
        })
        .unwrap();
    assert_eq!(h.submit(1, slow), Admission::Denied);
    assert_eq!(h.submit(0, first), Admission::Pending);
    assert_eq!(h.submit(0, first), Admission::Pending);
    assert_eq!(
        h.submit(
            0,
            Command {
                input: LEFT,
                ..first
            }
        ),
        Admission::Conflict
    );
    assert_eq!(h.submit(0, slow), Admission::Pending);
    let cmd = q.propose(LEFT).unwrap();
    assert_eq!(h.submit(1, cmd), Admission::Pending);
    let origin = h.sealed();
    assert!(h.seal(|_| Err("store offline".into())).is_err());
    assert_eq!(origin, h.sealed());
    let a = seal(&mut h);
    assert_eq!(a.tick, 1);
    assert_eq!(a.accepted, [Some(slow), Some(cmd)]);
    assert_eq!(a.accepted_at(slow.id()), Some((1, 0)));
    assert_eq!(a.accepted_at(cmd.id()), Some((1, 1)));
    assert_eq!(a.accepted_at(lost.id()), None);
    assert_eq!(
        a.accepted_at(CommandId {
            seat: 255,
            ..cmd.id()
        }),
        None
    );
    let mut invalid = r.arena.clone();
    invalid.rows.clear();
    assert!(origin.replay(&invalid, &a).is_err());
    let mut altered = origin;
    altered.state_hash[1] ^= 1;
    assert!(altered.replay(&r.arena, &a).is_err());
    let b = seal(&mut h);
    assert_eq!(b.accepted, [Some(first), None]);
    assert_eq!(b.effects, [Effect::Dash { seat: 0 }]);
    assert_eq!(
        b.occurrence(0),
        Some((
            OccurrenceId {
                run: RUN,
                number: 1
            },
            b.effects[0]
        ))
    );
    assert_eq!(b.occurrence(1), None);
    assert_eq!(h.submit(0, lost), Admission::Expired);
    assert_eq!(h.submit(0, slow), Admission::Duplicate(Box::new(a.clone())));
    assert!(p.receive(std::slice::from_ref(&b)).is_err());
    assert_eq!(p.confirmed(), origin);
    for client in [&mut p, &mut q] {
        assert_eq!(
            client.receive(&[a.clone(), a.clone(), b.clone()]).unwrap(),
            b.effects
        );
        assert!(client.receive(&[b.clone(), a.clone()]).unwrap().is_empty());
        assert_eq!(client.confirmed(), h.sealed());
        assert_eq!(client.depth(), 0);
    }
    let pending = p.propose(LEFT).unwrap();
    let stale = h.baseline(0);
    h.fence().unwrap();
    assert_eq!(h.submit(0, pending), Admission::Denied);
    assert_eq!(h.submit(0, slow), Admission::Duplicate(Box::new(a)));
    p.rebase(h.baseline(0)).unwrap();
    assert!(p.rebase(stale).is_err());
    assert_eq!(p.local(), None);
    assert!(p.receive(&[b]).is_err());
    for _ in 0..WINDOW {
        seal(&mut h);
    }
    assert_eq!(h.submit(0, slow), Admission::Expired);
    assert_eq!(h.history().1.len(), WINDOW);
}

#[test]
fn order_and_moving_gate_witnesses() {
    for profile in [Profile::Confirmed, Profile::Rollback] {
        let mut r = rules(profile);
        r.arena.target = 1;
        let mut h = host(&r);
        let mut p = player(&r, &h, 0);
        let mut q = player(&r, &h, 1);
        assert_eq!(h.sealed().state.star, Cell { x: 8, y: 5 });
        for t in 1..=223 {
            for (i, c, dir) in [(1, &mut q, LEFT), (0, &mut p, RIGHT)] {
                let cmd = c.propose(dir).unwrap();
                assert_eq!(h.submit(i, cmd), Admission::Pending);
            }
            let row = seal(&mut h);
            if t == 43 {
                assert_eq!(
                    row.effects,
                    [
                        Effect::Collect {
                            seat: 0,
                            at: Cell { x: 8, y: 5 }
                        },
                        Effect::Win { seat: 0 }
                    ]
                );
                assert_eq!(h.sealed().state.position, [Cell { x: 8, y: 5 }; 2]);
            } else if t == 223 {
                assert_eq!(row.effects, [Effect::Restart]);
            } else {
                assert!(row.effects.is_empty());
            }
            for c in [&mut p, &mut q] {
                assert_eq!(c.receive(std::slice::from_ref(&row)).unwrap(), row.effects);
                assert_eq!(c.confirmed(), h.sealed());
            }
        }
    }
    // The upper opening moves over stationary P1 at tick two. Both ends move on that tick.
    let mut r = rules(Profile::Confirmed);
    r.arena.gate_period = 2;
    r.arena.rows = ["#######", "#.==1*#", "#....*#", "#2~~..#", "#######"]
        .map(String::from)
        .into();
    let mut h = host(&r);
    let c = command(&h, 0, LEFT);
    h.submit(0, c);
    assert!(seal(&mut h).effects.is_empty());
    let pre = h.sealed();
    let row = seal(&mut h);
    assert_eq!(
        row.effects,
        [Effect::Cross {
            seat: 0,
            from: Cell { x: 3, y: 1 },
            to: Cell { x: 3, y: 3 }
        }]
    );
    assert_eq!(pre.replay(&r.arena, &row).unwrap(), h.sealed());
    assert!(seal(&mut h).effects.is_empty());
    seal(&mut h);
    seal(&mut h);
    assert_eq!(
        seal(&mut h).effects,
        [Effect::Cross {
            seat: 0,
            from: Cell { x: 3, y: 3 },
            to: Cell { x: 3, y: 1 }
        }]
    );
}

#[test]
fn full_depth_corrections_keep_only_local_motion_and_release_once() {
    for mode in [Profile::Confirmed, Profile::Rollback] {
        let r = rules(mode);
        for depth in [0, 1, 6, 12, 30, 60, 120] {
            let mut h = host(&r);
            let mut p = player(&r, &h, 0);
            let mut q = player(&r, &h, 1);
            let mut cmds = Vec::new();
            for i in 0..depth {
                cmds.push(
                    p.propose(Input {
                        dash: i == 0,
                        ..RIGHT
                    })
                    .unwrap(),
                );
            }
            assert_eq!(p.local().is_some(), mode == Profile::Rollback && depth > 0);
            assert_eq!(p.confirmed(), h.sealed());
            if depth == WINDOW {
                assert!(p.propose(IDLE).is_err());
                assert_eq!(p.depth(), WINDOW);
            }
            let remote = q.propose(Input { dash: true, ..LEFT }).unwrap();
            h.submit(1, remote);
            let first = seal(&mut h);
            for c in [&mut p, &mut q] {
                assert_eq!(
                    c.receive(std::slice::from_ref(&first)).unwrap(),
                    [Effect::Dash { seat: 1 }]
                );
            }
            assert_eq!(p.depth(), depth);
            assert_eq!(p.confirmed(), h.sealed());
            if depth == WINDOW {
                assert_eq!(h.submit(0, *cmds.last().unwrap()), Admission::Rebase);
                h.fence().unwrap();
                let mut corrupt = h.baseline(0);
                corrupt.checkpoint.state.score[0] += 1;
                assert!(p.rebase(corrupt).is_err());
                assert_eq!(p.depth(), depth);
                p.rebase(h.baseline(0)).unwrap();
                assert_eq!(p.depth(), 0);
            } else {
                let mut cues = Vec::new();
                for cmd in cmds {
                    assert_eq!(h.submit(0, cmd), Admission::Pending);
                    let row = seal(&mut h);
                    cues.extend(p.receive(&[row.clone(), row]).unwrap());
                    assert_eq!(p.confirmed(), h.sealed());
                }
                assert_eq!(
                    cues.iter()
                        .filter(|e| matches!(e, Effect::Dash { seat: 0 }))
                        .count(),
                    usize::from(depth > 0)
                );
            }
        }
    }
}

#[test]
fn restore_all_cuts_and_detect_reconverging_events() {
    let r = rules(Profile::Rollback);
    let mut h = host(&r);
    let mut cuts = vec![h.sealed()];
    let mut rows = Vec::new();
    for i in 0..120 {
        let cmd = command(
            &h,
            0,
            if i == 6 {
                Input {
                    dash: true,
                    ..RIGHT
                }
            } else {
                RIGHT
            },
        );
        h.submit(0, cmd);
        rows.push(seal(&mut h));
        cuts.push(h.sealed());
    }
    for i in 0..=120 {
        let mut cp: Checkpoint =
            serde_json::from_slice(&serde_json::to_vec(&cuts[i]).unwrap()).unwrap();
        cp.validate(&r.arena, BUILD, cuts[i].anchor()).unwrap();
        for (j, row) in rows.iter().enumerate().skip(i) {
            cp = cp.replay(&r.arena, row).unwrap();
            assert_eq!(cp, cuts[j + 1]);
        }
    }
    let mut corrupt = rows[6].clone();
    corrupt.effects.clear();
    assert!(
        cuts[6]
            .replay(&r.arena, &corrupt)
            .unwrap_err()
            .contains("ordered effects")
    );
    let mut hidden = serde_json::to_value(cuts[6]).unwrap();
    hidden["state"]["draw"] = 99.into();
    let hidden: Checkpoint = serde_json::from_value(hidden).unwrap();
    assert!(hidden.validate(&r.arena, BUILD, cuts[6].anchor()).is_err());
    let mut input = rows[7].clone();
    input.accepted[0].as_mut().unwrap().observed -= 1;
    assert!(
        cuts[7]
            .replay(&r.arena, &input)
            .unwrap_err()
            .contains("prefix")
    );
    // One different accepted direction, followed by an equal direction while movement is cooling down.
    let mut runs = [host(&r), host(&r)];
    for (i, h) in runs.iter_mut().enumerate() {
        for dir in [RIGHT, if i == 0 { LEFT } else { RIGHT }, RIGHT] {
            h.submit(0, command(h, 0, dir));
            seal(h);
        }
    }
    let [a, b] = runs.map(|h| h.sealed());
    assert_eq!(a.state_hash, b.state_hash);
    assert_ne!(a.prefix, b.prefix);
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn one_writer_reopens_with_history_and_rejects_corruption() {
    use store::MatchStore;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private");
    let r = rules(Profile::Rollback);
    let open = || MatchStore::open(&path, r.arena.clone(), BUILD);
    let mut db = open().unwrap();
    assert!(open().is_err());
    let mut times = Vec::new();
    for _ in 0..500 {
        let start = Instant::now();
        let c = command(db.host(), 0, RIGHT);
        db.submit(0, c);
        db.seal().unwrap();
        times.push(start.elapsed());
    }
    times.sort();
    let cp = db.host().sealed();
    let first = db.host().history().1.front().unwrap().clone();
    let stale = command(db.host(), 0, LEFT);
    let tape = path.join("match.tape");
    let size = tape.metadata().unwrap().len();
    assert!(size < 1024 * 1024);
    eprintln!(
        "500 durable seals p50 {:?}, p95 {:?}, p99 {:?}, file {size} bytes",
        times[249], times[474], times[494]
    );
    drop(db);
    assert_eq!(store::verify(&path, r.arena.clone(), BUILD).unwrap(), cp);
    assert!(MatchStore::open(&path, r.arena.clone(), [0; 32]).is_err());
    let mut restored = open().unwrap();
    assert_eq!(restored.host().sealed(), cp);
    assert_eq!(restored.submit(0, stale), Admission::Denied);
    let cmd = first.accepted[0].unwrap();
    assert_eq!(
        restored.submit(0, cmd),
        Admission::Duplicate(Box::new(first))
    );
    assert_eq!(
        restored.submit(0, Command { sequence: 1, ..cmd }),
        Admission::Expired
    );
    assert_eq!(
        restored.submit(0, Command { input: LEFT, ..cmd }),
        Admission::Conflict
    );
    restored.seal().unwrap();
    drop(restored);
    let bytes = std::fs::read(&tape).unwrap();
    let mut oversized = vec![b' '; 4001];
    oversized.extend_from_slice(&bytes);
    std::fs::write(&tape, oversized).unwrap();
    assert!(
        open().is_err(),
        "reject oversized headers before deserializing"
    );
    let mut oversized = bytes.clone();
    oversized.splice(bytes.len() - 1..bytes.len() - 1, [b' '; 4001]);
    std::fs::write(&tape, oversized).unwrap();
    assert!(
        open().is_err(),
        "reject oversized receipts before deserializing"
    );
    let last = bytes[..bytes.len() - 1]
        .iter()
        .rposition(|&byte| byte == b'\n')
        .unwrap();
    std::fs::write(&tape, &bytes[..=last]).unwrap();
    assert!(
        open().is_err(),
        "whole-record truncation must not roll back a published tick"
    );
    std::fs::write(&tape, &bytes[..bytes.len() - 2]).unwrap();
    assert!(open().is_err());
}

#[path = "cohort/relay.rs"]
mod relay;

#[path = "cohort/qualification.rs"]
mod qualification;

#[path = "cohort/sluice.rs"]
mod sluice;
