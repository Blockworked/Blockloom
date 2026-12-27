use blockloom_net::announce::Announcer;
use blockloom_net::game::{InputSample, Invite, LanClient, LanHost, Region, Snapshot};
use blockloom_net::relay::{HostPass, Relay};
use blockloom_net::{ClientOptions, Impairment, ServerOptions};
use std::time::{Duration, Instant};

const GAME: [u8; 32] = [42; 32];

fn spin(mut drive: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(12);
    while !drive() {
        assert!(Instant::now() < end, "Timed out driving a relay room");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn local() -> (Relay, HostPass) {
    let relay = Relay::bind("127.0.0.1:0".parse().unwrap(), 2).unwrap();
    let pass = relay.pass(0, relay.local_addr()).unwrap();
    assert!(HostPass::decode(&pass.encode()).unwrap() == pass);
    assert!(Invite::decode(&pass.encode()).is_err());
    (relay, pass)
}

fn open(pass: &HostPass, limit: usize) -> LanHost {
    LanHost::relayed(
        pass,
        GAME,
        Snapshot {
            tick: 1,
            epoch: 1,
            scene: "Game".into(),
            ..Default::default()
        },
        ServerOptions {
            max_peers: limit,
            ..Default::default()
        },
    )
    .unwrap()
}

fn ready(relay: &mut Relay, host: &mut LanHost) -> Invite {
    spin(|| {
        relay.poll();
        host.poll();
        assert_eq!(host.relay_error(), None);
        host.ready()
    });
    let encoded = host.invite().encode();
    assert!(HostPass::decode(&encoded).is_err());
    assert!(Announcer::new("Room", host.invite()).is_err());
    let invite = Invite::decode(&encoded).unwrap();
    assert!(invite == *host.invite());
    invite
}

fn join(invite: Invite) -> LanClient {
    LanClient::connect(invite, GAME, ClientOptions::default()).unwrap()
}

#[test]
fn multiple_players_exchange_game_data_over_an_outbound_only_room() {
    let (mut relay, pass) = local();
    let mut host = open(&pass, 2);
    let invite = ready(&mut relay, &mut host);
    assert!(
        !invite
            .encode()
            .contains(pass.encode().split('|').next_back().unwrap())
    );
    let mut a = join(invite.clone());
    let mut b = LanClient::connect(
        invite.clone(),
        GAME,
        ClientOptions {
            impairment: Impairment::one_way(50, 0.01, 7),
            ..Default::default()
        },
    )
    .unwrap();
    spin(|| {
        relay.poll();
        host.poll();
        a.poll().unwrap();
        b.poll().unwrap();
        a.state().is_some() && b.state().is_some()
    });
    assert_eq!(relay.occupancy(), (1, 2));
    assert_ne!(a.seat(), b.seat());
    assert_eq!(host.seats().len(), 2);
    let mut rejected = join(invite);
    spin(|| {
        relay.poll();
        host.poll();
        a.poll().unwrap();
        b.poll().unwrap();
        rejected.poll().is_err()
    });
    let mut snap = a.state().unwrap().clone();
    snap.tick += 1;
    snap.regions.insert(
        "map/page".into(),
        Region {
            revision: 1,
            data: vec![23; 65_000].into(),
        },
    );
    host.publish(snap).unwrap();
    for tick in 1..=12 {
        b.send_input(tick, InputSample::default()).unwrap();
    }
    spin(|| {
        relay.poll();
        host.poll();
        a.poll().unwrap();
        b.poll().unwrap();
        host.step_input(b.seat().unwrap());
        a.state().unwrap().tick == 2
            && b.state().unwrap().tick == 2
            && host.input_tick(b.seat().unwrap()) >= 10
    });
    assert_eq!(
        b.state().unwrap().regions["map/page"].data.as_ref(),
        vec![23; 65_000]
    );
    drop(host);
    spin(|| {
        relay.poll();
        a.poll().is_err() && b.poll().is_err()
    });
    assert_eq!(relay.occupancy(), (0, 0));
}

#[test]
fn duplicate_host_and_prior_invites_are_denied() {
    let (mut relay, pass) = local();
    let mut host = open(&pass, 1);
    let old = ready(&mut relay, &mut host);
    let mut other = open(&pass, 1);
    spin(|| {
        relay.poll();
        host.poll();
        other.poll();
        assert!(!other.ready());
        other.relay_error().is_some()
    });
    drop(host);
    spin(|| {
        relay.poll();
        relay.occupancy() == (0, 0)
    });
    let mut host = open(&pass, 1);
    let fresh = ready(&mut relay, &mut host);
    assert!(fresh.relay != old.relay);
    let mut stale = join(old);
    spin(|| {
        relay.poll();
        host.poll();
        stale.poll().is_err()
    });
    assert!(host.seats().is_empty());
    let mut guest = join(fresh);
    spin(|| {
        relay.poll();
        host.poll();
        guest.poll().unwrap();
        guest.state().is_some()
    });
}

#[test]
fn the_room_does_not_replace_the_game_certificate_or_admission_check() {
    let (mut relay, pass) = local();
    let mut host = open(&pass, 4);
    let invite = ready(&mut relay, &mut host);
    let mut wrong_key = invite.clone();
    wrong_key.token[0] ^= 1;
    let mut wrong_pin = invite.clone();
    wrong_pin.fingerprint.0[0] ^= 1;
    let mut wrong_hop = invite.clone();
    wrong_hop.relay.as_mut().unwrap().fingerprint.0[0] ^= 1;
    let mut rejected = vec![join(wrong_key), join(wrong_pin), join(wrong_hop)];
    spin(|| {
        relay.poll();
        host.poll();
        rejected.retain_mut(|c| c.poll().is_ok());
        assert!(host.seats().is_empty());
        rejected.is_empty()
    });
    let mut guest = join(invite);
    spin(|| {
        relay.poll();
        host.poll();
        guest.poll().unwrap();
        guest.state().is_some()
    });
    assert_eq!(host.seats().len(), 1);
}
