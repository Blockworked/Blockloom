use super::*;
use std::fs;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Counter {
    cells: Vec<u32>,
    pending: bool,
}

thread_local! {
    static FAILED_ARRIVAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Snapshot for Counter {
    const PROFILE: &'static str = "test/counter/1";
    type Action = u32;

    fn validate(&self, _: Point, _: Option<&Self>) -> Result<()> {
        if self.pending || self.cells.len() != 1 {
            return Err("Unsettled counter: complete the turn".into());
        }
        Ok(())
    }

    fn landing(&self) -> Result<()> {
        if self.cells[0] == 13 || (self.cells[0] == 14 && FAILED_ARRIVAL.get()) {
            return Err("Endpoint blocked: cancel the trip".into());
        }
        Ok(())
    }

    fn observed(&self, fact: &str) -> Result<bool> {
        match fact {
            "empty" => Ok(self.cells == [0]),
            _ => Err("Unsupported fact".into()),
        }
    }

    fn advance(&mut self, delta: u32, _: Event) -> Result<()> {
        self.pending = delta == 0;
        self.cells[0] += delta;
        Ok(())
    }
}

type Game = Session<Counter>;
const ROOT: BranchId = BranchId(1);
const CHILD: BranchId = BranchId(2);
const START: Point = Point {
    branch: ROOT,
    turn: 0,
};

fn create(path: &Path) -> Game {
    Game::create(
        path,
        "Home",
        Counter {
            cells: vec![0],
            pending: false,
        },
    )
    .unwrap()
}

fn fork() -> Change<u32> {
    Change::Fork {
        from: START,
        name: "Home".into(),
    }
}

fn apply(game: &mut Game, change: Change<u32>) {
    assert_eq!(
        game.commit(&game.ticket(), change).unwrap(),
        Outcome::Applied
    );
}

#[test]
fn historical_cut_duplicate_names_stale_views_and_retired_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("family");
    let mut game = create(&dir);
    assert!(Game::open(&dir).is_err());
    let initial = game.ticket();
    assert!(game.commit(&initial, fork()).is_err());
    apply(&mut game, Change::Save);
    apply(&mut game, Change::Play(7));
    apply(&mut game, Change::Save);
    let original = serde_json::to_vec(game.active()).unwrap();
    apply(&mut game, fork());
    assert_eq!(game.head().state.cells, [0]);
    assert_eq!(game.active().id, CHILD);
    assert_eq!(game.active().name, "Home");
    let old = game.ticket();
    apply(&mut game, Change::Play(9));
    assert_eq!(serde_json::to_vec(&game.branches()[0]).unwrap(), original);
    assert_eq!(
        game.commit(&old, Change::Play(9)),
        Ok(Outcome::AlreadyApplied)
    );
    assert!(game.commit(&old, Change::Play(10)).is_err());
    assert!(game.commit(&initial, Change::Play(1)).is_err());
    assert!(game.commit(&game.ticket(), Change::Delete(CHILD)).is_err());
    apply(&mut game, Change::Select(ROOT));
    assert_eq!(game.head().state.cells, [7]);
    apply(&mut game, Change::Select(CHILD));
    assert!(game.commit(&old, Change::Play(9)).is_err());
    apply(&mut game, Change::Delete(ROOT));
    drop(game);
    for _ in 0..2 {
        let game = Game::open(&dir).unwrap();
        let parent = &game.branches()[0];
        assert!(parent.head().is_none());
        assert_eq!(parent.checkpoints.len(), 1);
        assert_eq!(parent.checkpoints[0].state.cells, [0]);
        assert_eq!(game.active().origin, Origin::Fork(START));
        assert_eq!(game.head().state.cells, [9]);
    }
    let mut game = Game::open(&dir).unwrap();
    assert!(game.commit(&game.ticket(), Change::Select(ROOT)).is_err());
    assert!(game.commit(&game.ticket(), fork()).is_err());
    apply(&mut game, Change::Play(3));
    assert_eq!(game.head().state.cells, [12]);
    apply(&mut game, Change::Save);
    apply(
        &mut game,
        Change::Fork {
            from: Point {
                branch: CHILD,
                turn: 2,
            },
            name: "Home".into(),
        },
    );
    assert_eq!(game.active().id.number(), 3);
    assert_eq!(game.head().state.cells, [12]);
    let mut other = create(&tmp.path().join("second"));
    assert!(other.commit(&initial, Change::Play(1)).is_err());
}

#[test]
fn delete_failure_is_retryable_even_after_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("family");
    let mut game = create(&dir);
    apply(&mut game, Change::Save);
    apply(&mut game, fork());
    let before = fs::read(dir.join("heads")).unwrap();
    let ticket = game.ticket();
    disk::FAULT.set("fail");
    assert!(game.commit(&ticket, Change::Delete(ROOT)).is_err());
    disk::FAULT.set("");
    assert_eq!(game.ticket(), ticket);
    assert!(game.branches()[0].head().is_some());
    drop(game);
    assert_eq!(fs::read(dir.join("heads")).unwrap(), before);
    let mut game = Game::open(&dir).unwrap();
    game.commit(&ticket, Change::Delete(ROOT)).unwrap();
    drop(game);
    let mut game = Game::open(&dir).unwrap();
    assert_eq!(
        game.commit(&ticket, Change::Delete(ROOT)),
        Ok(Outcome::AlreadyApplied)
    );
    assert!(game.branches()[0].head().is_none());
}

#[test]
fn invalid_or_missing_file_never_becomes_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("family");
    let mut game = create(&dir);
    let heads = dir.join("heads");
    let before = fs::read(&heads).unwrap();
    assert!(game.commit(&game.ticket(), Change::Play(0)).is_err());
    assert_eq!(fs::read(&heads).unwrap(), before);
    fs::rename(&heads, dir.join("kept")).unwrap();
    assert!(game.commit(&game.ticket(), Change::Save).is_err());
    assert!(!heads.exists());
    fs::create_dir(&heads).unwrap();
    assert!(game.commit(&game.ticket(), Change::Save).is_err());
    fs::remove_dir(&heads).unwrap();
    let mut corrupt = before.clone();
    corrupt[0] ^= 1;
    for bytes in [vec![], b"{".to_vec(), corrupt] {
        fs::write(&heads, &bytes).unwrap();
        assert!(game.commit(&game.ticket(), Change::Save).is_err());
        assert_eq!(fs::read(&heads).unwrap(), bytes);
    }
    drop(game);
    assert!(Game::open(&dir).is_err());
    assert!(
        Game::create(
            &dir,
            "New",
            Counter {
                cells: vec![0],
                pending: false
            }
        )
        .is_err()
    );
    assert_eq!(fs::read(&dir.join("kept")).unwrap(), before);
    assert_eq!(fs::read(&heads).unwrap()[0], before[0] ^ 1);
}

#[test]
fn all_roots_checked_before_any_operation_even_with_valid_checksum() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("family");
    let mut game = create(&dir);
    apply(&mut game, Change::Save);
    apply(&mut game, fork());
    apply(&mut game, Change::Delete(ROOT));
    let path = dir.join("heads");
    let junk = dir.join(".unowned");
    fs::write(&junk, "precious").unwrap();
    for (pointer, value) in [
        ("/selected", json!(1)),
        ("/selected", json!(null)),
        ("/selected", json!(99)),
        ("/branches/0/origin", json!({"Fork":{"branch":2,"turn":0}})),
        ("/branches/1/origin/Fork/branch", json!(2)),
        ("/branches/1/origin/Fork/branch", json!(0)),
        ("/branches/1/origin/Fork/branch", json!([1])),
        ("/branches/1/origin/Fork/turn", json!(999)),
        ("/branches/1/id", json!(1)),
        ("/branches/0/checkpoints/0/state/pending", json!(true)),
        ("/branches/0/checkpoints/0/state/cells", json!([123])),
        ("/branches/0/checkpoints", json!([null])),
        ("/profile", json!("other/game")),
        ("/format", json!(2)),
    ] {
        let mut data = serde_json::to_value(&game.book).unwrap();
        *data.pointer_mut(pointer).unwrap() = value;
        let body = match serde_json::from_value::<Book<Counter>>(data.clone()) {
            Ok(bad) => {
                assert!(bad.validate().is_err(), "invalid typed root at {pointer}");
                serde_json::to_vec(&bad).unwrap()
            }
            Err(_) => serde_json::to_vec(&data).unwrap(),
        };
        let mut raw = Sha256::digest(&body).to_vec();
        raw.extend(body);
        fs::write(&path, &raw).unwrap();
        assert!(game.disk.read::<Counter>().is_err(), "{pointer}");
        for op in [
            Change::Save,
            Change::Play(1),
            fork(),
            Change::Select(ROOT),
            Change::Delete(ROOT),
        ] {
            assert!(game.commit(&game.ticket(), op).is_err(), "{pointer}");
        }
        assert_eq!(fs::read(&path).unwrap(), raw);
        assert_eq!(fs::read_to_string(&junk).unwrap(), "precious");
    }
    drop(game);
    assert!(Game::open(&dir).is_err());
}

#[test]
fn crash_writer() {
    let Some(dir) = std::env::var_os("LOOM_CHECKPOINT_TEST_CHILD") else {
        return;
    };
    let phase = std::env::var("LOOM_CHECKPOINT_TEST_PHASE").unwrap();
    if std::env::var("LOOM_CHECKPOINT_CUT").as_deref() == Ok("create") {
        disk::FAULT.set(Box::leak(phase.into_boxed_str()));
        create(Path::new(&dir));
        panic!("creation boundary missed");
    }
    let mut game = Game::open(Path::new(&dir)).unwrap();
    let change = if let Ok(operation) = std::env::var("LOOM_CHECKPOINT_CUT") {
        let op = trial(&mut game, &operation);
        let bytes = serde_json::to_vec(&game.ticket()).unwrap();
        fs::write(Path::new(&dir).join("retry"), bytes).unwrap();
        op
    } else {
        Change::Play(5)
    };
    disk::FAULT.set(Box::leak(phase.into_boxed_str()));
    apply(&mut game, change);
    panic!("boundary missed");
}

#[test]
fn interrupt_real_writer_and_retry_after_two_cold_reads() {
    for phase in ["partial", "synced", "published", "durable"] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("family");
        let mut game = create(&dir);
        apply(&mut game, Change::Save);
        apply(&mut game, fork());
        let ticket = game.ticket();
        drop(game);
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "checkpoint::tests::crash_writer"])
            .env("LOOM_CHECKPOINT_TEST_CHILD", &dir)
            .env("LOOM_CHECKPOINT_TEST_PHASE", phase)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(73));
        let committed = matches!(phase, "published" | "durable");
        for _ in 0..2 {
            let game = Game::open(&dir).unwrap();
            assert_eq!(game.active().id, CHILD);
            assert_eq!(game.head().state.cells, [if committed { 5 } else { 0 }]);
            assert_eq!(game.branches()[0].head().unwrap().state.cells, [0]);
        }
        let mut game = Game::open(&dir).unwrap();
        assert_eq!(
            game.commit(&ticket, Change::Play(5)).unwrap(),
            if committed {
                Outcome::AlreadyApplied
            } else {
                Outcome::Applied
            }
        );
        assert_eq!(game.head().state.cells, [5]);
    }
}

#[test]
fn a_recording_is_not_a_turn_and_a_note_is_not_a_repair() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("world");
    let mut game = create(&path);
    game.set_access(Access::Read);
    apply(&mut game, Change::Save);
    let read_only = game.recordings().next().unwrap();
    game.set_access(Access::Import);
    apply(&mut game, Change::Play(7));
    apply(&mut game, Change::Save);
    let event = game.recordings().last().unwrap();
    apply(&mut game, fork());
    let mut guessed = event;
    guessed.id.sequence = 2;
    let ticket = game.ticket();
    for denied in [read_only, guessed] {
        assert!(game.commit(&ticket, Change::Import(denied)).is_err());
    }
    assert_eq!(game.inspect(event).unwrap().cells, [7]);
    game.set_access(Access::Closed);
    assert!(game.inspect(event).is_err());
    assert_eq!(game.recordings().count(), 0);
    assert!(game.commit(&ticket, Change::Import(event)).is_err());
    game.set_access(Access::Import);
    apply(&mut game, Change::Import(event));
    assert_eq!(game.head().state.cells, [0]);
    let note = game.observation().unwrap();
    assert_eq!(note.source, event);
    assert_eq!(note.recipient.branch, CHILD);
    assert_ne!(event.id, note.id);
    drop(game);
    let mut game = Game::open(&path).unwrap();
    assert!(game.observation().is_none());
    assert!(game.commit(&ticket, Change::Import(event)).is_err());
    game.set_access(Access::Import);
    assert_eq!(
        game.commit(&ticket, Change::Import(event)),
        Ok(Outcome::AlreadyApplied)
    );
    assert!(game.commit(&game.ticket(), Change::Import(event)).is_err());
    apply(&mut game, Change::Delete(ROOT));
    assert_eq!(game.observation(), Some(note));
    assert_eq!(game.inspect(event).unwrap().cells, [7]);
    assert_eq!(game.head().state.cells, [0]);
}

#[test]
fn a_decision_pins_the_import_and_rechecks_permission_before_play_and_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("proof");
    let mut game = create(&path);
    game.set_access(Access::Import);
    apply(&mut game, Change::Save);
    let source = game.recordings().next().unwrap();
    apply(&mut game, fork());
    apply(&mut game, Change::Play(7));
    apply(&mut game, Change::Import(source));
    let note = game.observation().unwrap();
    let ticket = game.ticket();
    let decide = |note| Change::Decide {
        note,
        fact: "empty".into(),
        yes: 1,
        no: 2,
    };
    let mut stale = note;
    stale.id.sequence += 1;
    let before = fs::read(path.join("heads")).unwrap();
    assert!(game.commit(&ticket, decide(stale)).is_err());
    game.set_access(Access::Read);
    assert!(game.commit(&ticket, decide(note)).is_err());
    game.set_access(Access::Import);
    let calls = std::cell::Cell::new(0);
    assert!(
        game.commit_if(&ticket, decide(note), || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        })
        .is_err()
    );
    assert!(calls.get() >= 2);
    assert_eq!(fs::read(path.join("heads")).unwrap(), before);
    assert_eq!(game.commit(&ticket, decide(note)), Ok(Outcome::Applied));
    assert_eq!(game.head().state.cells, [8]);
    assert_eq!(game.inspect(source).unwrap().cells, [0]);
    drop(game);
    let mut reopened = Game::open(&path).unwrap();
    assert!(reopened.commit(&ticket, decide(note)).is_err());
    reopened.set_access(Access::Import);
    assert_eq!(
        reopened.commit(&ticket, decide(note)),
        Ok(Outcome::AlreadyApplied)
    );
    assert_eq!(reopened.head().state.cells, [8]);
    assert_eq!(reopened.observation(), Some(note));
}

#[test]
fn equal_numbered_events_are_distinct_across_families() {
    let tmp = tempfile::tempdir().unwrap();
    let record = |name| {
        let mut game = create(&tmp.path().join(name));
        game.set_access(Access::Import);
        apply(&mut game, Change::Save);
        apply(&mut game, fork());
        let event = game.recordings().next().unwrap();
        (game, event)
    };
    let (mut a, here) = record("a");
    let (_, elsewhere) = record("b");
    assert_eq!(here.point, elsewhere.point);
    assert_eq!(here.id.sequence, elsewhere.id.sequence);
    assert_ne!(here.id, elsewhere.id);
    assert!(a.inspect(elsewhere).is_err());
    assert!(a.commit(&a.ticket(), Change::Import(elsewhere)).is_err());
    apply(&mut a, Change::Import(here));
    assert_eq!(a.observation().unwrap().source, here);
    let mut changed = disk::copy(&a.book).unwrap();
    let Status::Live(cut) = &mut changed.branches[1].status else {
        unreachable!()
    };
    cut.note.as_mut().unwrap().recipient.turn = 0;
    assert!(changed.validate().is_err());
}

#[cfg(unix)]
#[test]
fn replacing_the_locked_marker_cannot_give_two_writers() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("room");
    let mut first = create(&path);
    let marker = path.join("family");
    let moved = path.join("held");
    fs::rename(&marker, &moved).unwrap();
    fs::copy(&moved, &marker).unwrap();
    let mut next = Game::open(&path).unwrap();
    let before = fs::read(path.join("heads")).unwrap();
    assert!(first.commit(&first.ticket(), Change::Save).is_err());
    assert_eq!(fs::read(path.join("heads")).unwrap(), before);
    apply(&mut next, Change::Save);
}

const DEPART: Transfer = Transfer::Depart {
    from: Point {
        branch: CHILD,
        turn: 0,
    },
    to: START,
};

fn operation(name: &str) -> Change<u32> {
    use Transfer::*;
    match name {
        "fork" => fork(),
        "delete" => Change::Delete(ROOT),
        "bind" => Change::Travel(Bind),
        "depart" => Change::Travel(DEPART),
        "ready" => Change::Travel(Ready),
        "activate" => Change::Travel(Activate),
        "cancel" => Change::Travel(Cancel),
        "ack" => Change::Travel(Acknowledge),
        "spend" => Change::Travel(Spend),
        _ => unreachable!(),
    }
}

fn trial(game: &mut Game, name: &str) -> Change<u32> {
    if matches!(name, "save" | "import") {
        game.set_access(Access::Import);
        return if name == "save" {
            Change::Save
        } else {
            Change::Import(game.recordings().next().unwrap())
        };
    }
    game.enable_travel(true);
    if !matches!(name, "fork" | "delete" | "bind") {
        apply(game, operation("bind"));
        if name != "depart" {
            apply(game, operation("depart"));
            if name != "ready" && name != "cancel" {
                apply(game, operation("ready"));
                if name != "activate" {
                    apply(game, operation("activate"));
                    if name == "spend" {
                        apply(game, operation("ack"));
                    }
                }
            }
        }
    }
    operation(name)
}

fn terminate_at(dir: &Path, op: &str, boundary: &str) -> Ticket {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "checkpoint::tests::crash_writer"])
        .env("LOOM_CHECKPOINT_TEST_CHILD", dir)
        .env("LOOM_CHECKPOINT_CUT", op)
        .env("LOOM_CHECKPOINT_TEST_PHASE", boundary)
        .output()
        .unwrap();
    assert_eq!(
        status.status.code(),
        Some(73),
        "{op} {boundary}: {status:?}"
    );
    serde_json::from_slice(&fs::read(dir.join("retry")).unwrap()).unwrap()
}

#[test]
fn interruption_keeps_the_record_and_its_observation_atomic() {
    for op in ["save", "import"] {
        for boundary in ["partial", "synced", "published", "durable"] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("archive");
            let mut game = create(&dir);
            game.set_access(Access::Import);
            apply(&mut game, Change::Save);
            let source = game.recordings().next().unwrap();
            apply(&mut game, fork());
            apply(&mut game, Change::Play(7));
            let before = game.ticket();
            drop(game);
            let ticket = terminate_at(&dir, op, boundary);
            assert_eq!(ticket, before);
            let committed = matches!(boundary, "published" | "durable");
            let bytes = fs::read(dir.join("heads")).unwrap();
            for _ in 0..2 {
                let mut game = Game::open(&dir).unwrap();
                assert!(game.recordings().next().is_none());
                assert!(game.observation().is_none());
                if op == "import" {
                    assert!(game.commit(&ticket, Change::Import(source)).is_err());
                }
                game.set_access(Access::Import);
                assert_eq!(
                    game.ticket().revision,
                    ticket.revision + u64::from(committed)
                );
                assert_eq!(
                    game.recordings().count(),
                    1 + usize::from(committed && op == "save")
                );
                assert_eq!(
                    game.observation().map(|n| n.source),
                    (committed && op == "import").then_some(source)
                );
                assert_eq!(fs::read(dir.join("heads")).unwrap(), bytes);
            }
            let mut game = Game::open(&dir).unwrap();
            let retry = trial(&mut game, op);
            assert_eq!(
                game.commit(&ticket, retry).unwrap(),
                if committed {
                    Outcome::AlreadyApplied
                } else {
                    Outcome::Applied
                }
            );
            assert_eq!(game.recordings().count(), 1 + usize::from(op == "save"));
            assert_eq!(
                game.observation().map(|n| n.source),
                (op == "import").then_some(source)
            );
            assert_eq!(game.inspect(source).unwrap().cells, [0]);
            assert_eq!(game.head().state.cells, [7]);
            if committed {
                assert_eq!(fs::read(dir.join("heads")).unwrap(), bytes);
            }
        }
    }
}

#[test]
fn terminate_at_every_publish_boundary_of_each_custody_phase_and_root_change() {
    for op in [
        "fork", "delete", "bind", "depart", "ready", "activate", "cancel", "ack", "spend",
    ] {
        for boundary in ["partial", "synced", "published", "durable"] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("trip");
            let mut game = create(&dir);
            apply(&mut game, Change::Save);
            apply(&mut game, fork());
            drop(game);
            let ticket = terminate_at(&dir, op, boundary);
            let committed = matches!(boundary, "published" | "durable");
            let bytes = fs::read(dir.join("heads")).unwrap();
            for _ in 0..2 {
                let mut game = Game::open(&dir).unwrap();
                assert_eq!(
                    game.ticket().revision,
                    ticket.revision + u64::from(committed)
                );
                assert_eq!(game.controlled(), !game.custody().bound());
                assert!(!game.ready());
                assert_eq!(game.custody().spent(), op == "spend" && committed);
                if committed {
                    if game.custody().bound() {
                        assert!(game.commit(&ticket, operation(op)).is_err());
                    }
                    game.enable_travel(true);
                    assert_eq!(
                        game.commit(&ticket, operation(op)),
                        Ok(Outcome::AlreadyApplied)
                    );
                    assert!(game.commit(&ticket, Change::Save).is_err());
                    assert_eq!(game.controlled(), !game.custody().bound());
                    assert!(!game.ready());
                }
                assert_eq!(fs::read(dir.join("heads")).unwrap(), bytes);
            }
            if !committed {
                let mut game = Game::open(&dir).unwrap();
                game.enable_travel(true);
                if matches!(op, "depart" | "activate" | "spend") {
                    assert!(game.commit(&ticket, operation(op)).is_err());
                    apply(
                        &mut game,
                        operation(if op == "activate" { "ready" } else { "ack" }),
                    );
                    assert!(game.commit(&ticket, operation(op)).is_err());
                }
                apply(&mut game, operation(op));
                assert_eq!(game.custody().spent(), op == "spend");
            }
        }
    }
}

#[test]
fn stale_endpoint_failed_arrival_revocation_and_cancel_preserve_one_entitlement() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("trip");
    let mut game = create(&dir);
    game.enable_travel(true);
    assert!(game.commit(&game.ticket(), operation("bind")).is_err());
    apply(&mut game, Change::Save);
    apply(&mut game, Change::Play(13));
    apply(&mut game, fork());
    assert!(game.commit(&game.ticket(), operation("bind")).is_err());
    apply(&mut game, fork());
    apply(&mut game, Change::Select(CHILD));
    assert!(game.check_bind().unwrap_err().contains("#1"));
    assert!(game.commit(&game.ticket(), operation("bind")).is_err());
    apply(&mut game, Change::Select(ROOT));
    apply(&mut game, Change::Play(1));
    apply(&mut game, Change::Select(CHILD));
    game.check_bind().unwrap();
    apply(&mut game, operation("bind"));
    let old = game.ticket();
    assert!(game.commit(&old, operation("depart")).is_err());
    let Transfer::Depart { from, .. } = DEPART else {
        unreachable!()
    };
    apply(
        &mut game,
        Change::Travel(Transfer::Depart {
            from,
            to: Point { turn: 2, ..START },
        }),
    );
    assert_eq!(game.custody().holder(), None);
    let pending = fs::read(dir.join("heads")).unwrap();
    FAILED_ARRIVAL.set(true);
    assert!(
        game.commit(&game.ticket(), operation("ready"))
            .unwrap_err()
            .contains("blocked")
    );
    for blocked in [
        operation("activate"),
        operation("spend"),
        operation("ack"),
        Change::Save,
        Change::Play(1),
        Change::Delete(ROOT),
        Change::Select(ROOT),
        fork(),
    ] {
        assert!(game.commit(&game.ticket(), blocked).is_err());
    }
    game.enable_travel(false);
    assert!(game.commit(&game.ticket(), operation("cancel")).is_err());
    drop(game);
    assert_eq!(fs::read(dir.join("heads")).unwrap(), pending);
    let mut game = Game::open(&dir).unwrap();
    assert!(!game.controlled());
    game.enable_travel(true);
    apply(&mut game, operation("cancel"));
    FAILED_ARRIVAL.set(false);
    assert_eq!(game.custody().holder(), Some(CHILD));
    assert!(!game.controlled());
    apply(&mut game, operation("ack"));
    assert!(game.controlled() && game.custody().spendable());
    let ticket = game.ticket();
    apply(&mut game, operation("spend"));
    assert_eq!(
        game.commit(&ticket, operation("spend")),
        Ok(Outcome::AlreadyApplied)
    );
    assert!(game.commit(&game.ticket(), operation("spend")).is_err());
    assert!(!game.custody().spendable());
}

#[test]
fn lost_reply_after_activation_disarms_the_old_installation() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("room");
    let mut game = create(&path);
    apply(&mut game, Change::Save);
    apply(&mut game, fork());
    let activate = trial(&mut game, "activate");
    let ticket = game.ticket();
    disk::FAULT.set("late");
    assert!(
        game.commit(&ticket, activate)
            .unwrap_err()
            .contains("uncertain")
    );
    disk::FAULT.set("");
    assert!(game.requires_reopen() && !game.ready() && !game.controlled());
    assert!(game.commit(&ticket, operation("cancel")).is_err());
    drop(game);
    let mut reopened = Game::open(&path).unwrap();
    reopened.enable_travel(true);
    assert_eq!(reopened.custody().phase(), Phase::Activated);
    assert_eq!(reopened.custody().holder(), Some(ROOT));
    assert_eq!(
        reopened.commit(&ticket, operation("activate")),
        Ok(Outcome::AlreadyApplied)
    );
    assert!(!reopened.controlled());
    apply(&mut reopened, operation("ack"));
    assert!(reopened.controlled());
}

#[test]
fn near_quota_preserves_transit_and_reserves_a_fresh_baseline_ack() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("family");
    let mut game = create(&dir);
    apply(&mut game, Change::Save);
    apply(&mut game, fork());
    let ready = trial(&mut game, "ready");
    let before = fs::read(dir.join("heads")).unwrap();
    let old_limit = disk::WRITE_LIMIT.replace(16);
    assert!(game.commit(&game.ticket(), ready).is_err());
    assert_eq!(game.custody().phase(), Phase::Transit);
    assert_eq!(fs::read(dir.join("heads")).unwrap(), before);
    disk::WRITE_LIMIT.set(before.len() as u64 + 512);
    apply(&mut game, operation("ready"));
    apply(&mut game, operation("activate"));
    apply(&mut game, operation("ack"));
    drop(game);
    let mut reopened = Game::open(&dir).unwrap();
    reopened.enable_travel(true);
    apply(&mut reopened, operation("ack"));
    apply(&mut reopened, operation("spend"));
    assert!(
        reopened
            .commit(&reopened.ticket(), Change::Play(1))
            .unwrap_err()
            .contains("reserve")
    );
    assert!(reopened.custody().spent());
    disk::WRITE_LIMIT.set(old_limit);
}

#[test]
fn lost_permission_after_staging_never_grants_a_note_or_control() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("family");
    let mut game = create(&dir);
    game.set_access(Access::Import);
    apply(&mut game, Change::Save);
    let record = game.recordings().next().unwrap();
    apply(&mut game, fork());
    let denied = |game: &mut Game, ticket: &Ticket, op| {
        let before = fs::read(dir.join("heads")).unwrap();
        let once = std::cell::Cell::new(true);
        let result = game.commit_if(ticket, op, || once.replace(false));
        assert!(result.unwrap_err().contains("permission changed"));
        assert_eq!(fs::read(dir.join("heads")).unwrap(), before);
        assert!(!game.requires_reopen());
    };
    let ticket = game.ticket();
    denied(&mut game, &ticket, Change::Import(record));
    assert!(game.observation().is_none());
    assert_eq!(game.ticket(), ticket);
    let ack = trial(&mut game, "ack");
    let ticket = game.ticket();
    denied(&mut game, &ticket, ack);
    assert!(!game.controlled());
    assert_eq!(game.ticket(), ticket);
    apply(&mut game, operation("ack"));
    assert!(game.controlled());
    denied(&mut game, &ticket, operation("ack"));
    let incomplete = tmp.path().join("new");
    let once = std::cell::Cell::new(true);
    assert!(
        Game::create_if(
            &incomplete,
            "New",
            Counter {
                cells: vec![0],
                pending: false
            },
            || once.replace(false)
        )
        .is_err()
    );
    assert!(!incomplete.join("heads").exists());
    assert!(Game::open(&incomplete).is_err());
}

#[test]
fn ready_and_activated_require_an_admissible_destination_on_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let mut game = create(&tmp.path().join("journey"));
    apply(&mut game, Change::Save);
    apply(&mut game, fork());
    let activate = trial(&mut game, "activate");
    for operation in [None, Some(activate)] {
        if let Some(change) = operation {
            apply(&mut game, change);
        }
        let mut bad = disk::copy(&game.book).unwrap();
        for branch in &mut bad.branches {
            let Status::Live(head) = &mut branch.status else {
                unreachable!()
            };
            head.state.cells[0] = 13;
            for saved in &mut branch.checkpoints {
                saved.state.cells[0] = 13;
            }
        }
        assert!(bad.validate().unwrap_err().contains("blocked"));
    }
}

#[test]
fn rejected_provenance_remains_rejected_with_canonical_bytes_and_a_valid_checksum() {
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("family");
    let mut game = create(&dir);
    game.set_access(Access::Import);
    apply(&mut game, Change::Save);
    apply(&mut game, Change::Play(1));
    apply(&mut game, Change::Save);
    let event = game.recordings().last().unwrap();
    apply(&mut game, fork());
    apply(&mut game, Change::Import(event));
    apply(&mut game, Change::Save);
    apply(&mut game, Change::Delete(ROOT));
    assert_eq!(game.branches()[0].checkpoints.len(), 2);
    let original = fs::read(dir.join("heads")).unwrap();
    let mut foreign = create(&tmp.path().join("foreign"));
    foreign.set_access(Access::Import);
    apply(&mut foreign, Change::Save);
    let other = foreign.recordings().next().unwrap();
    let retained: Book<Counter> = disk::copy(&game.book).unwrap();
    drop(game);
    let sentinel = dir.join("unowned");
    fs::write(&sentinel, b"preserve").unwrap();
    let reject = |mutate: &dyn Fn(&mut Book<Counter>)| {
        let mut invalid = disk::copy(&retained).unwrap();
        mutate(&mut invalid);
        assert!(invalid.validate().is_err());
        let body = serde_json::to_vec(&invalid).unwrap();
        let mut bytes = Sha256::digest(&body).to_vec();
        bytes.extend(body);
        fs::write(dir.join("heads"), &bytes).unwrap();
        assert!(Game::open(&dir).is_err());
        assert_eq!(fs::read(dir.join("heads")).unwrap(), bytes);
        assert_eq!(fs::read(&sentinel).unwrap(), b"preserve");
    };
    reject(&|b| {
        b.branches[0].checkpoints.pop();
    });
    reject(&|b| b.branches[0].checkpoints[1].record.as_mut().unwrap().access = Access::Closed);
    reject(&|b| b.branches[0].checkpoints[0].record = Some(other));
    reject(&|b| b.branches[1].born = 1);
    reject(&|b| {
        b.branches[1].checkpoints[0]
            .note
            .as_mut()
            .unwrap()
            .recipient
            .branch = ROOT
    });
    reject(&|b| {
        b.branches[1].checkpoints[0]
            .note
            .as_mut()
            .unwrap()
            .id
            .sequence = event.id.sequence
    });
    reject(&|b| {
        let Status::Live(head) = &mut b.branches[1].status else {
            unreachable!()
        };
        head.note = None;
    });
    fs::write(dir.join("heads"), original).unwrap();
    let mut reopened = Game::open(&dir).unwrap();
    reopened.set_access(Access::Import);
    assert_eq!(reopened.observation().unwrap().source, event);
    assert_eq!(reopened.inspect(event).unwrap().cells, [1]);
    assert_eq!(reopened.head().state.cells, [0]);
}

#[test]
fn interrupted_creation_never_promotes_temporary_files_or_starts_over() {
    use std::collections::BTreeMap;
    for phase in ["partial", "synced", "published", "durable"] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("first");
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "checkpoint::tests::crash_writer"])
            .env("LOOM_CHECKPOINT_TEST_CHILD", &dir)
            .env("LOOM_CHECKPOINT_CUT", "create")
            .env("LOOM_CHECKPOINT_TEST_PHASE", phase)
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(73));
        let contents = || {
            fs::read_dir(&dir)
                .unwrap()
                .map(|item| {
                    let file = item.unwrap();
                    (file.file_name(), fs::read(file.path()).unwrap())
                })
                .collect::<BTreeMap<_, _>>()
        };
        let original = contents();
        let published = matches!(phase, "published" | "durable");
        assert_eq!(dir.join("heads").exists(), published);
        assert!(original.len() >= 2);
        for _ in 0..2 {
            if published {
                let game = Game::open(&dir).unwrap();
                assert_eq!(game.ticket().revision, 0);
                assert_eq!(game.head().state.cells, [0]);
            } else {
                assert!(Game::open(&dir).is_err());
            }
            assert!(
                Game::create(
                    &dir,
                    "Replacement",
                    Counter {
                        cells: vec![99],
                        pending: false
                    }
                )
                .is_err()
            );
            assert_eq!(contents(), original);
        }
    }
}
