use super::*;

#[test]
fn wire_retries_after_a_lease_change_return_only_the_original_receipt() {
    use sim::Command;
    let folder = std::env::temp_dir().join(format!(
        "blockloom-receipts-{}",
        Project::starter("test", blockloom_core::scene::Mode::TwoD).id
    ));
    let manifest = [24; 32];
    let link = Host::open("127.0.0.1:0".parse().unwrap(), manifest, default()).unwrap();
    let mut room = host::Room::open(&folder, link, Arena::default(), manifest).unwrap();
    let mut peers = [0, 1].map(|i| Guest::connect(&room.invite(i), manifest, default()).unwrap());
    let mut original: Option<sim::Receipt> = None;
    let mut rejected = Vec::new();
    let mut historical = 0;
    let mut delivered = [0; 2];
    let mut sequences = [Vec::new(), Vec::new()];
    let mut retry_tick = None;
    let start = Instant::now();
    while retry_tick.is_none_or(|t| room.tick() < t + 4) || historical == 0 || rejected.len() < 4 {
        assert!(
            start.elapsed() < Duration::from_secs(6),
            "No receipt at tick {}",
            room.tick()
        );
        room.poll().unwrap();
        for (seat, peer) in peers.iter_mut().enumerate() {
            let mut send = Vec::new();
            for packet in peer.poll().unwrap() {
                match decode(&packet).unwrap() {
                    Reply::Install(b) => send.push(Request::Installed {
                        lease: b.lease,
                        anchor: b.anchor,
                    }),
                    Reply::Ready(lease) if seat == 0 => {
                        if let Some(row) = &original {
                            let old = row.accepted[0].unwrap();
                            assert_ne!(lease, old.lease);
                            retry_tick = Some(row.tick);
                            for cmd in [
                                old,
                                Command {
                                    input: default(),
                                    ..old
                                },
                                Command { sequence: 1, ..old },
                                Command { sequence: 4, ..old },
                                Command {
                                    seat: 1,
                                    lease,
                                    ..old
                                },
                            ] {
                                send.push(Request::Move(cmd));
                            }
                        } else {
                            let run = room.cut().run;
                            let cmd = Command {
                                run,
                                seat: 0,
                                sequence: 3,
                                lease,
                                observed: 0,
                                input: Input {
                                    dx: 1,
                                    dy: 0,
                                    dash: true,
                                },
                            };
                            // Sequence 1 is lost. Both copies of 3 arrive before 2.
                            for c in [
                                cmd,
                                cmd,
                                Command {
                                    sequence: 2,
                                    input: default(),
                                    ..cmd
                                },
                            ] {
                                send.push(Request::Move(c));
                            }
                        }
                    }
                    Reply::Ready(_) => (),
                    Reply::Tick(row) => {
                        delivered[seat] += row.effects.len();
                        if let Some(cmd) = row.accepted[0] {
                            sequences[seat].push(cmd.sequence);
                            if seat == 0 && cmd.sequence == 3 {
                                assert_eq!(row.effects, [Effect::Dash { seat: 0 }]);
                                send.push(Request::Refresh(row.lease));
                                assert!(original.replace(row).is_none());
                            }
                        }
                    }
                    Reply::Historical(row) => {
                        assert_eq!(seat, 0);
                        assert_eq!(Some(&row), original.as_ref());
                        historical += 1;
                    }
                    Reply::Rejected { id, reason } => {
                        assert_eq!(seat, 0);
                        assert_eq!(room.cut().run, id.run);
                        rejected.push((id.seat, id.sequence, reason));
                    }
                }
            }
            for request in send {
                peer.send(&encode(&request).unwrap()).unwrap();
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(historical, 1);
    assert_eq!(sequences, [vec![2, 3], vec![2, 3]]);
    assert_eq!(delivered, [1, 1]);
    assert_eq!(room.cut().event_cursor, 1);
    assert_eq!(room.cut().high, [3, 0]);
    assert_eq!(
        rejected,
        [
            (0, 3, Rejection::Conflict),
            (0, 1, Rejection::Expired),
            (0, 4, Rejection::Denied),
            (1, 3, Rejection::Denied),
        ]
    );
    drop(room);
    std::fs::remove_dir_all(folder).unwrap();
}
