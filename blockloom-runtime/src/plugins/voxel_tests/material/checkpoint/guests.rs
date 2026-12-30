//! Ordinary guests follow geometry and poses. Only the host owns the material cut.
use super::*;
use crate::plugins::voxel_tests::lan::{Guest, open};
use blockloom_plugin_host::world::Outcome;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

// Each player's mesh receipts belong to its simulation thread.
type Inspect = Box<dyn FnOnce(&mut Guest) + Send>;
struct Peer(mpsc::Sender<Inspect>);

impl Peer {
    fn join<'a>(scope: &'a thread::Scope<'a, '_>, host: &App) -> Self {
        let connect = Guest::connection(host);
        let (tx, rx) = mpsc::channel::<Inspect>();
        scope.spawn(move || {
            let mut guest = connect();
            for inspect in rx {
                guest.update();
                inspect(&mut guest);
            }
        });
        Self(tx)
    }

    fn view<T: Send + 'static>(&self, check: impl FnOnce(&mut Guest) -> T + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        self.0
            .send(Box::new(move |guest| {
                tx.send(check(guest)).unwrap();
            }))
            .unwrap();
        rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    fn no_inventory(&self, cut: &Value) {
        let cut = cut.clone();
        self.view(move |g| {
            assert!(g.ready());
            assert!(g.app.world().resource::<Living>().world().is_none());
            let member = row(&g.app);
            assert!(member["position"].is_array(), "{member}");
            assert!(member["tank"].is_null(), "{member}");
            for (op, args) in [
                ("material_transition", cut),
                (
                    "tank_transfer",
                    json!({"owner":"cistern","sequence":6,"amount":-500,"vx":0,"vy":0,"vz":0}),
                ),
            ] {
                let outcomes = crate::plugins::act_for_test(
                    &mut g.app.world_mut().non_send_mut::<Engine>(),
                    ID,
                    op,
                    args,
                );
                let failed = outcomes.iter().any(|o| matches!(o, Outcome::Error { .. }));
                let denied = outcomes.iter().any(
                    |o| matches!(o, Outcome::Log { text, .. } if text.contains("follows a host")),
                );
                assert!(failed && denied, "{op}: {outcomes:?}");
            }
        })
    }
}

fn wait_for(
    host: &mut App,
    guests: &[Peer],
    ready: impl Fn(&mut Guest) -> bool + Copy + Send + 'static,
) {
    let limit = Instant::now() + Duration::from_secs(12);
    loop {
        advance(host, 1);
        let mut synced = true;
        for guest in guests {
            synced &= guest.view(ready);
        }
        if synced {
            return;
        }
        if Instant::now() >= limit {
            for peer in guests {
                let state =
                    peer.view(|g| g.ready().then(|| (blocks(&g.app), g.member("assembly/1"))));
                eprintln!("last guest geometry {state:?}");
            }
            panic!("guest never caught up with {:?}", row(host)["position"]);
        }
        thread::sleep(Duration::from_millis(2));
    }
}

fn wait_loaded(host: &mut App, guests: &[Peer], cut: &Value) {
    advance(host, 120);
    check_cargo(host, 2500, 5);
    let target: [f32; 3] = serde_json::from_value(row(host)["position"].clone()).unwrap();
    wait_for(host, guests, move |g| {
        g.ready()
            && blocks(&g.app) == [0, 3]
            && g.member("assembly/1")
                .is_some_and(|(_, _, pos)| pos.distance(Vec3::from(target)) < 0.02)
    });
    for guest in guests {
        guest.no_inventory(cut);
        assert_eq!(guest.view(|g| blocks(&g.app)), [0, 3]);
    }
    check_cargo(host, 2500, 5);
}

#[test]
fn guests_see_the_moved_bank_and_body_across_a_full_host_restart() {
    let mut project = cargo();
    guard(&mut project, "valve");
    let slot = Slot::new(&project.id);
    let mut host = play_slot(project.clone(), &slot.0);
    advance(&mut host, 32);
    open(&mut host);
    let (saved, receipt, cut) = thread::scope(|scope| {
        let mut peers = vec![Peer::join(scope, &host)];
        wait_for(&mut host, &peers, |g| g.ready() && blocks(&g.app) == [2, 0]);
        act(&mut host, "assemble", lift());
        wait_for(&mut host, &peers, |g| g.member("assembly/1").is_some());
        let cut = probe(&host);
        peers[0].no_inventory(&cut);
        assert_eq!(blocks(&host), [2, 0]);
        assert_eq!(values(&host).inventories()[3].water, 0);
        assert_eq!(
            act(&mut host, "material_transition", cut.clone())["status"],
            "accepted"
        );
        advance(&mut host, 30);
        check_cargo(&mut host, 2500, 5);
        peers.push(Peer::join(scope, &host));
        wait_loaded(&mut host, &peers, &cut);
        assert_eq!(heights(&mut host), [1., 2.]);
        let saved = save(&mut host);
        (saved, row(&host)["tank"]["receipt"].clone(), cut)
    });
    crate::lan::close(&mut host.world_mut().non_send_mut::<Engine>());
    drop(host);

    let mut host = play_slot(project, &slot.0);
    advance(&mut host, 6);
    assert_eq!(report("saved_tick"), saved.to_string());
    open(&mut host);
    thread::scope(|scope| {
        let peers = [Peer::join(scope, &host), Peer::join(scope, &host)];
        wait_loaded(&mut host, &peers, &cut);
        assert_eq!(row(&host)["tank"]["receipt"], receipt);
        reverse(&mut host);
        wait_for(&mut host, &peers, |g| blocks(&g.app) == [2, 0]);
        assert_eq!(row(&host)["tank"]["receipt"], receipt);
        check_cargo(&mut host, 2500, 5);
    });
    crate::lan::close(&mut host.world_mut().non_send_mut::<Engine>());
}
