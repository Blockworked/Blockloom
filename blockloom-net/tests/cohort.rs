//! The qualified profiles use a separate two-seat protocol on real loopback UDP.
use blockloom_net::cohort::{Guest, Host, HostEvent, MAX_FRAME};
use blockloom_net::game::{Invite, build_hash};
use blockloom_net::{Client, ClientOptions, Event, Impairment, ServerOptions};
use std::time::{Duration, Instant};

fn build() -> [u8; 32] {
    build_hash(b"cohort fixture")
}

fn host(impairment: Impairment) -> Host {
    Host::open(
        "127.0.0.1:0".parse().unwrap(),
        build(),
        ServerOptions {
            impairment,
            ..Default::default()
        },
    )
    .unwrap()
}

fn until(mut step: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(12);
    while !step() {
        assert!(Instant::now() < end, "timed out on loopback");
        std::thread::sleep(Duration::from_micros(500));
    }
}

fn join(host: &mut Host, seat: usize) -> Guest {
    let mut guest = Guest::connect(&host.invite(seat), build(), Default::default()).unwrap();
    assert!(guest.send(b"too early").is_err());
    let mut joined = false;
    until(|| {
        for event in host.poll() {
            assert_eq!(event, HostEvent::Joined(seat));
            assert!(!joined);
            joined = true;
            host.send(seat, b"baseline").unwrap();
        }
        let data = guest.poll().unwrap();
        if data.is_empty() {
            return false;
        }
        assert_eq!(data, [b"baseline".to_vec()]);
        true
    });
    assert!(joined);
    guest
}

fn invitation(host: &Host, seat: usize) -> Invite {
    Invite::decode(host.invite(seat).strip_prefix("cohort/1|").unwrap()).unwrap()
}

#[test]
fn pinned_manifest_and_private_seat_are_checked_on_both_sides() {
    let mut host = host(Default::default());
    let code = host.invite(1);
    assert!(code != host.invite(0));
    assert!(code.len() <= 512);
    assert!(Guest::connect(&code, [0; 32], Default::default()).is_err());
    let invite = invitation(&host, 1);
    assert!(Guest::connect(&invite.encode(), build(), Default::default()).is_err());
    let mut owner = join(&mut host, 1);
    for field in 0..3 {
        let mut wrong = invite.clone();
        match field {
            0 => wrong.token[0] ^= 1,
            1 => wrong.build[31] ^= 1,
            _ => wrong.fingerprint.0[31] ^= 1,
        }
        let code = format!("cohort/1|{}", wrong.encode());
        let mut guest = Guest::connect(&code, wrong.build, Default::default()).unwrap();
        until(|| {
            assert!(host.poll().is_empty());
            assert!(owner.poll().unwrap().is_empty());
            guest.poll().is_err()
        });
        assert!(guest.send(b"no").is_err());
        assert!(host.stats(1).is_some());
    }
    let mut stock =
        Client::connect(invite.address, invite.fingerprint, Default::default()).unwrap();
    until(|| {
        assert!(host.poll().is_empty());
        assert!(!stock.poll().contains(&Event::Established));
        stock.is_closed()
    });
    owner.send(b"still mine").unwrap();
    until(|| {
        owner.poll().unwrap();
        host.poll() == [HostEvent::Data(1, b"still mine".to_vec())]
    });
}

fn raw_guest(host: &mut Host) -> (Client, Vec<u8>) {
    let invite = invitation(host, 0);
    let mut client = Client::connect(
        invite.address,
        invite.fingerprint,
        ClientOptions {
            alpn: b"blockloom-cohort/1".to_vec(),
            ..Default::default()
        },
    )
    .unwrap();
    until(|| {
        assert!(host.poll().is_empty());
        client.poll().contains(&Event::Established)
    });
    let mut hello = 64u16.to_le_bytes().to_vec();
    hello.extend(invite.build);
    hello.extend(invite.token);
    (client, hello)
}

#[test]
fn delayed_hello_and_replaced_writer_never_take_the_new_baseline() {
    let mut host = host(Default::default());
    let (mut late, hello) = raw_guest(&mut host);
    let mut old = join(&mut host, 0);
    let mut other = join(&mut host, 1);
    late.send_stream(0, &hello, false).unwrap();
    until(|| {
        late.poll();
        assert!(host.poll().is_empty());
        late.is_closed()
    });
    let mut next = Guest::connect(&host.invite(0), build(), Default::default()).unwrap();
    let mut left = false;
    let mut replaced = false;
    let mut closed = false;
    let mut fresh = false;
    until(|| {
        let batch = host.poll();
        if batch.contains(&HostEvent::Joined(0)) {
            assert_eq!(batch, [HostEvent::Left(0), HostEvent::Joined(0)]);
        }
        for event in batch {
            match event {
                HostEvent::Left(0) => {
                    assert!(!left);
                    left = true;
                }
                HostEvent::Joined(0) => {
                    assert!(left);
                    assert!(!replaced);
                    replaced = true;
                    host.send(0, b"new baseline").unwrap();
                }
                HostEvent::Data(0, frame) if !replaced => assert_eq!(frame, b"old"),
                _ => panic!("unexpected event {event:?}"),
            }
        }
        if !closed {
            match old.poll() {
                Ok(frames) => {
                    assert!(frames.is_empty());
                    let _ = old.send(b"old");
                }
                Err(_) => closed = true,
            }
        }
        assert!(other.poll().unwrap().is_empty());
        for frame in next.poll().unwrap() {
            assert_eq!(frame, b"new baseline");
            assert!(!fresh);
            fresh = true;
        }
        fresh && closed
    });
    next.send(b"fresh").unwrap();
    until(|| {
        next.poll().unwrap();
        host.poll() == [HostEvent::Data(0, b"fresh".to_vec())]
    });
    host.kick(0);
    assert_eq!(host.poll(), [HostEvent::Left(0)]);
    assert!(host.send(0, b"after kick").is_err());
    assert!(host.stats(0).is_none());
    assert!(host.stats(1).is_some());
    until(|| {
        assert!(host.poll().is_empty());
        next.poll().is_err()
    });
}

#[test]
fn pre_baseline_input_and_invalid_batches_close_without_partial_delivery() {
    for (send_baseline, rejected) in [
        (false, vec![1, 0, 7]),
        (true, vec![1, 0, 7, 255, 255]),
        (true, [1, 0, 7].repeat(129)),
    ] {
        let mut host = host(Default::default());
        let (mut client, hello) = raw_guest(&mut host);
        // Deliver just one byte of the length. No partial hello grants a seat.
        client.send_stream(0, &hello[..1], false).unwrap();
        let before = host.link_stats().received;
        until(|| {
            client.poll();
            assert!(host.poll().is_empty());
            host.link_stats().received > before
        });
        assert!(host.stats(0).is_none());
        client.send_stream(0, &hello[1..], false).unwrap();
        until(|| {
            client.poll();
            host.poll() == [HostEvent::Joined(0)]
        });
        if send_baseline {
            host.send(0, b"baseline").unwrap();
        }
        client.send_stream(0, &rejected, false).unwrap();
        until(|| {
            client.poll();
            let events = host.poll();
            if events.is_empty() {
                return false;
            }
            assert_eq!(events, [HostEvent::Left(0)]);
            true
        });
        assert!(host.stats(0).is_none());
    }
}

#[test]
fn two_impaired_streams_deliver_fragmented_and_batched_messages_in_order() {
    let fault = |seed| Impairment {
        loss: 0.05,
        duplicate: 0.2,
        delay: Duration::from_millis(5),
        jitter: Duration::from_millis(10),
        seed,
    };
    let mut host = host(fault(42));
    let mut guests = [1, 0].map(|seat| {
        Guest::connect(
            &host.invite(seat),
            build(),
            ClientOptions {
                impairment: fault(18 + seat as u64),
                ..Default::default()
            },
        )
        .unwrap()
    });
    const N: usize = 72;
    let message = |seat, n, from_host| {
        let size = if n == 0 { MAX_FRAME } else { 2048 };
        let mut bytes = vec![n as u8; size];
        bytes[0] = seat as u8;
        bytes[1] = u8::from(from_host);
        bytes
    };
    let mut sent = [false; 2];
    let mut down = [0; 2];
    let mut up = [0; 2];
    until(|| {
        for event in host.poll() {
            match event {
                HostEvent::Joined(seat) => {
                    assert!(!sent[seat]);
                    sent[seat] = true;
                    assert!(host.send(seat, &[]).is_err());
                    assert!(host.send(seat, &vec![0; MAX_FRAME + 1]).is_err());
                    for n in 0..N {
                        host.send(seat, &message(seat, n, true)).unwrap();
                    }
                }
                HostEvent::Data(seat, bytes) => {
                    assert_eq!(bytes, message(seat, up[seat], false));
                    up[seat] += 1;
                }
                HostEvent::Left(seat) => panic!("lost seat {seat}"),
            }
        }
        for (index, guest) in guests.iter_mut().enumerate() {
            let seat = 1 - index;
            for bytes in guest.poll().unwrap() {
                let n = down[seat];
                assert_eq!(bytes, message(seat, n, true));
                if n == 0 {
                    assert!(guest.send(&[]).is_err());
                    assert!(guest.send(&vec![0; MAX_FRAME + 1]).is_err());
                }
                guest.send(&message(seat, n, false)).unwrap();
                down[seat] += 1;
            }
        }
        up == [N; 2] && down == [N; 2]
    });
    let stats = host.link_stats();
    println!("Host {stats:?}");
    assert!(stats.dropped > 0 && stats.duplicated > 0);
    for (index, guest) in guests.iter().enumerate() {
        let stats = guest.link_stats();
        println!("Guest {index} {stats:?}");
        assert!(stats.dropped > 0 && stats.duplicated > 0);
        let lower = (MAX_FRAME + (N - 1) * 2048) as u64;
        for wire in [host.stats(1 - index).unwrap(), guest.stats()] {
            assert!(wire.sent_bytes >= lower && wire.recv_bytes >= lower);
            assert_eq!(wire.queued_stream_bytes, 0);
        }
    }
}

#[derive(Default)]
struct Trace {
    joined: Option<u128>,
    commands: usize,
    echoes_us: Vec<u128>,
    max_outstanding: usize,
    max_batch: usize,
    max_queued: usize,
    host: blockloom_net::TransportStats,
}

fn probe<const N: usize>(seat: usize, n: usize) -> [u8; N] {
    let mut data = [n as u8; N];
    data[0] = seat as u8;
    data
}

// Transport echo only. No VM, rollback, durable writes, input device or renderer.
fn measure(rtt: u64, loss: usize) -> bool {
    const TICKS: usize = 180;
    let fault = |seed| Impairment::one_way(rtt, loss as f64 / 100., seed);
    let mut host = host(fault(42));
    let start = Instant::now();
    let mut guests = [0, 1].map(|seat| {
        Guest::connect(
            &host.invite(seat),
            build(),
            ClientOptions {
                impairment: fault(18 + seat as u64),
                ..Default::default()
            },
        )
        .unwrap()
    });
    let mut traces = [Trace::default(), Trace::default()];
    let mut sent = Vec::<Instant>::new();
    let mut clock = None;
    let status = 'run: loop {
        for event in host.poll() {
            match event {
                HostEvent::Joined(seat) => host.send(seat, &[seat as u8]).unwrap(),
                HostEvent::Left(_) => break 'run "left",
                HostEvent::Data(seat, data) => {
                    let trace = &mut traces[seat];
                    let n = trace.commands;
                    assert!(n < sent.len() && data == probe::<512>(seat, n));
                    trace.commands += 1;
                    if host.send(seat, &probe::<2048>(seat, n)).is_err() {
                        break 'run "host_full";
                    }
                }
            }
        }
        for (seat, guest) in guests.iter_mut().enumerate() {
            let trace = &mut traces[seat];
            let Ok(frames) = guest.poll() else {
                break 'run "closed";
            };
            trace.max_batch = trace.max_batch.max(frames.len());
            for data in frames {
                if trace.joined.is_none() {
                    assert_eq!(data, [seat as u8]);
                    trace.joined = Some(start.elapsed().as_micros());
                } else {
                    let n = trace.echoes_us.len();
                    assert!(n < trace.commands && data == probe::<2048>(seat, n));
                    trace.echoes_us.push(sent[n].elapsed().as_micros());
                }
            }
            if let Some(stats) = host.stats(seat) {
                trace.host = stats;
            }
            trace.max_queued = trace
                .max_queued
                .max(trace.host.queued_stream_bytes + guest.stats().queued_stream_bytes);
        }
        if traces.iter().all(|t| t.echoes_us.len() == TICKS) {
            break "complete";
        }
        if start.elapsed() >= Duration::from_secs(9) {
            break "deadline";
        }
        if traces.iter().all(|t| t.joined.is_some()) {
            let begin = clock.get_or_insert_with(Instant::now);
            while sent.len() < TICKS
                && (sent.len() as u128 * 1_000_000_000) / 60 <= begin.elapsed().as_nanos()
            {
                let n = sent.len();
                sent.push(Instant::now());
                for (seat, guest) in guests.iter_mut().enumerate() {
                    if guest.send(&probe::<512>(seat, n)).is_err() {
                        break 'run "guest_full";
                    }
                    let t = &mut traces[seat];
                    t.max_outstanding = t.max_outstanding.max(sent.len() - t.echoes_us.len());
                }
            }
        }
        std::thread::sleep(Duration::from_micros(500));
    };
    let wall = start.elapsed().as_millis();
    for (name, link) in [
        ("host", host.link_stats()),
        ("guest0", guests[0].link_stats()),
        ("guest1", guests[1].link_stats()),
    ] {
        println!(
            "packets,{rtt},{loss},{name},{},{},{},{}",
            link.sent, link.dropped, link.duplicated, link.received
        );
    }
    for (seat, mut t) in traces.into_iter().enumerate() {
        let tx = guests[seat].stats();
        t.echoes_us.sort_unstable();
        let n = t.echoes_us.len();
        let age = |p: usize| {
            if n == 0 {
                0
            } else {
                t.echoes_us[(p * n).div_ceil(100) - 1]
            }
        };
        let late = t.echoes_us.iter().filter(|&&us| us > 2_000_000).count();
        println!(
            "wire,{rtt},{loss},{seat},{status},{wall},{},{},{},{n},{},{},{},{},{},{},{},{late},{},{},{}",
            t.joined.unwrap_or_default(),
            sent.len(),
            t.commands,
            tx.sent_bytes,
            t.host.sent_bytes,
            tx.retransmitted,
            t.host.retransmitted,
            t.max_queued,
            t.max_batch,
            t.max_outstanding,
            age(50),
            age(95),
            age(99)
        );
    }
    status == "complete"
}

#[test]
#[ignore = "manual 60 Hz loopback measurement, 16 rows up to 9 s each"]
fn cohort_matrix() {
    println!("packets,rtt_ms,loss_pct,endpoint,attempted,dropped,duplicated,received");
    println!(
        "wire,rtt_ms,loss_pct,seat,status,wall_ms,join_us,sent,commands,echoes,up_bytes,down_bytes,up_retrans,down_retrans,max_queued_bytes,max_batch,max_outstanding,late_over_2s,p50_us,p95_us,p99_us"
    );
    let mut complete = 0;
    for rtt in [0, 50, 100, 200] {
        for loss in [0, 2, 5, 10] {
            let delivered = measure(rtt, loss);
            assert!(delivered || rtt > 0 || loss > 0, "clean control failed");
            complete += usize::from(delivered);
        }
    }
    println!("{complete}/16 conditions delivered every echo before the deadline");
}
