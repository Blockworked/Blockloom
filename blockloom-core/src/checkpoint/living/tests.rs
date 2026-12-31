use super::*;
use crate::checkpoint::{Change, Point, Session, Snapshot};

#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct Supply(LivingRoom);

impl Snapshot for Supply {
    const PROFILE: &'static str = "test/supply/1";
    type Action = ();

    fn validate(&self, at: Point, inherited: Option<&Self>) -> Result<(), String> {
        let start = inherited.map_or(0, |s| s.0.tick());
        if u64::from(self.0.tick()).checked_sub(u64::from(start)) != Some(at.turn) {
            return Err(INVALID.into());
        }
        self.0.validate()
    }

    fn advance(&mut self, (): (), _: crate::checkpoint::Event) -> Result<(), String> {
        self.0.advance()
    }

    fn can_retire(&self) -> Result<(), String> {
        self.0.can_retire()
    }
}

fn play(session: &mut Session<Supply>, command: Change<()>) {
    session.commit(&session.ticket(), command).unwrap();
}

#[test]
fn frozen_shipment_survives_fork_switch_retirement_and_reopening() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("supplies");
    let mut s = Session::create(&path, "Depot", Supply(LivingRoom::new().unwrap())).unwrap();
    let root = s.active().id;
    play(&mut s, Change::Play(()));
    play(&mut s, Change::Play(()));
    play(&mut s, Change::Save);
    let frozen = s.head().state.0.clone();
    assert_eq!((frozen.tick(), frozen.stock()), (2, 0));
    play(
        &mut s,
        Change::Fork {
            from: Point {
                branch: root,
                turn: 2,
            },
            name: "Express".into(),
        },
    );
    let child = s.active().id;
    assert_eq!(s.head().state.0, frozen);
    let ticket = s.ticket();
    play(&mut s, Change::Play(()));
    drop(s);
    let mut s = Session::<Supply>::open(&path).unwrap();
    assert_eq!(
        s.commit(&ticket, Change::Play(())).unwrap(),
        crate::checkpoint::Outcome::AlreadyApplied
    );
    assert_eq!(s.head().state.0.stock(), 2);
    play(&mut s, Change::Select(root));
    let before = s.ticket();
    assert!(s.commit(&before, Change::Delete(child)).is_err());
    assert_eq!(s.ticket(), before);
    for _ in 0..2 {
        drop(s);
        s = Session::<Supply>::open(&path).unwrap();
        assert_eq!(s.head().state.0, frozen);
        play(&mut s, Change::Select(child));
        assert_eq!(s.head().state.0.tick(), 3);
        play(&mut s, Change::Select(root));
    }
    play(&mut s, Change::Select(child));
    for _ in 0..3 {
        play(&mut s, Change::Play(()));
    }
    assert_eq!(s.head().state.0.stock(), 5);
    let end = s.ticket();
    assert!(s.commit(&end, Change::Play(())).is_err());
    assert_eq!(s.ticket(), end);
    play(&mut s, Change::Select(root));
    play(&mut s, Change::Delete(child));
    drop(s);
    let mut s = Session::<Supply>::open(&path).unwrap();
    assert_eq!(s.head().state.0, frozen);
    play(&mut s, Change::Play(()));
    assert_eq!(s.head().state.0.stock(), 2);
}

#[test]
fn altered_clock_queue_ledger_and_receipt_are_not_a_cut() {
    use serde_json::{Value, json};
    let start = LivingRoom::new().unwrap();
    for (field, value) in [
        ("/state/clock", json!(1)),
        ("/state/seen", json!(7)),
        ("/state/events", json!([])),
        ("/state/events/0/key/tick", json!(8)),
        ("/state/ledger/start/0", json!(99)),
        ("/state/senders/dispatch/next", json!(1)),
        ("/state/senders/dispatch/receipts/1/asked", json!("other")),
        ("/spec/clock/policy", json!("host")),
    ] {
        let mut data: Value = serde_json::from_str(&start.saved).unwrap();
        let slot = data.pointer_mut(field).unwrap();
        assert_ne!(*slot, value);
        *slot = value;
        let mut bad = start.clone();
        let saved: crate::living::world::Saved = serde_json::from_value(data).unwrap();
        bad.saved = serde_json::to_string(&saved).unwrap();
        assert!(bad.validate().is_err(), "{field}");
        assert!(bad.advance().is_err(), "{field}");
    }
    let mut too_large = start;
    too_large.saved = "x".repeat(MAX_BYTES + 1);
    assert!(too_large.validate().is_err());
}

#[test]
fn insufficient_work_never_publishes_half_of_an_arrival() {
    let mut room = LivingRoom::new().unwrap();
    room.advance().unwrap();
    room.advance().unwrap();
    let before = room.clone();
    for visits in [0, 1] {
        assert!(room.advance_with_budget(visits).is_err());
        assert_eq!(before, room);
    }
    room.advance().unwrap();
    assert_eq!(room.stock(), 2);
}

#[test]
fn debited_shipments_are_held_in_the_future_calendar_until_arrival() {
    let mut room = LivingRoom::new().unwrap();
    for tick in 0..=LAST {
        let world = World::open(
            serde_json::from_str(&room.saved).unwrap(),
            &Providers::default(),
        )
        .unwrap();
        let mut due = world
            .state()
            .events
            .iter()
            .map(|e| e.key.tick)
            .collect::<Vec<_>>();
        due.sort_unstable();
        let expected = [3, 6]
            .into_iter()
            .filter(|t| *t > i64::from(tick))
            .collect::<Vec<_>>();
        assert_eq!(due, expected);
        assert_eq!(world.state().seen, 0);
        assert_eq!(world.clock(), i64::from(tick));
        assert_eq!(
            world.stock(Holder::Region(1), 0) + world.stock(Holder::Region(2), 0),
            0
        );
        world.audit().unwrap();
        if tick != LAST {
            room.advance().unwrap();
        }
    }
}
