use super::*;
use std::fs;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Counter {
    cells: Vec<u32>,
    pending: bool,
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

    fn advance(&mut self, delta: u32, _: Point) -> Result<()> {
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
        let body = serde_json::to_vec(&data).unwrap();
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
    let mut game = Game::open(Path::new(&dir)).unwrap();
    let phase = std::env::var("LOOM_CHECKPOINT_TEST_PHASE").unwrap();
    disk::FAULT.set(Box::leak(phase.into_boxed_str()));
    apply(&mut game, Change::Play(5));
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
