//! Interrupt real writes in a disposable writer. A restart always loses installation grants.

use super::*;

fn intent(game: &Player, name: &str) -> (Transfer, Option<Transfer>) {
    match name {
        "depart" => (depart(&game.book), Some(Acknowledge)),
        "ready" => (Ready, None),
        "activate" => (Activate, Some(Ready)),
        "ack" => (Acknowledge, None),
        "cancel" => (Cancel, None),
        "spend" => (Spend, Some(Acknowledge)),
        _ => panic!("bad fault operation"),
    }
}

#[test]
fn writer() {
    let Ok(token) = std::env::var("LOOM_WRITER_TOKEN") else {
        return;
    };
    let here = std::env::current_dir().unwrap();
    assert_eq!(here, std::env::temp_dir().canonicalize().unwrap());
    assert!(
        here.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("loom-cap-")
    );
    assert_eq!(fs::read_to_string("test-token").unwrap(), token);
    let mut game = open(Path::new("family"));
    let (command, refresh) = intent(&game, &std::env::var("LOOM_WRITER_ACTION").unwrap());
    if let Some(refresh) = refresh {
        travel(&mut game, refresh);
    }
    let ticket = game.ticket();
    fs::write("retry-ticket", serde_json::to_vec(&ticket).unwrap()).unwrap();
    match std::env::var("LOOM_WRITER_FAULT").unwrap().as_str() {
        "fsize" => {
            let error = game.commit(&ticket, Change::Travel(command)).unwrap_err();
            assert!(
                error.contains("storage error") && error.contains("os error 27"),
                "{error}"
            );
            assert!(!game.requires_reopen());
            assert_eq!(game.ticket(), ticket);
            println!("{error}");
            return;
        }
        "partial" => disk::FAULT.set("partial"),
        "synced" => disk::FAULT.set("synced"),
        "published" => disk::FAULT.set("published"),
        "durable" => disk::FAULT.set("durable"),
        _ => panic!("bad boundary"),
    }
    travel(&mut game, command);
    panic!("writer survived the interruption");
}

fn interrupt(root: &Path, action: &str, fault: &str) -> Ticket {
    let token = uuid::Uuid::new_v4().to_string();
    fs::write(root.join("test-token"), &token).unwrap();
    let exe = std::env::current_exe().unwrap();
    let mut child = if fault == "fsize" {
        // Limit just the child. Ignoring SIGXFSZ makes write(2) return EFBIG.
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"trap "" XFSZ; ulimit -f 4096 || exit 77; exec "$@""#,
            "loom-cap",
        ])
        .arg(exe);
        cmd
    } else {
        Command::new(exe)
    };
    isolate(&mut child, root);
    let output = child
        .args([
            "--exact",
            "checkpoint::tests::capacity::faults::writer",
            "--nocapture",
        ])
        .env("LOOM_WRITER_TOKEN", &token)
        .env("LOOM_WRITER_ACTION", action)
        .env("LOOM_WRITER_FAULT", fault)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(if fault == "fsize" { 0 } else { 73 }),
        "{action} at {fault}: {output:?}"
    );
    if fault == "fsize" {
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .contains("os error 27")
        );
    }
    serde_json::from_slice(&fs::read(root.join("retry-ticket")).unwrap()).unwrap()
}

fn retry(root: &Path, action: &str, fault: &str) -> Player {
    let ticket = interrupt(root, action, fault);
    let dir = root.join("family");
    let mut game = open(&dir);
    let (command, refresh) = intent(&game, action);
    if matches!(fault, "published" | "durable") {
        assert_eq!(game.ticket().revision, ticket.revision + 1);
        let bytes = heads(&dir);
        assert_eq!(
            game.commit(&ticket, Change::Travel(command)),
            Ok(Outcome::AlreadyApplied)
        );
        assert!(!game.controlled() && !game.ready() && !game.spendable());
        assert!(heads(&dir) == bytes);
    } else {
        assert_eq!(game.ticket(), ticket);
        if let Some(refresh) = refresh {
            let why = game.commit(&ticket, Change::Travel(command)).unwrap_err();
            assert!(
                why.contains("suspended") || why.contains("Stale landing"),
                "{why}"
            );
            travel(&mut game, refresh);
            let why = game.commit(&ticket, Change::Travel(command)).unwrap_err();
            assert!(why.contains("Stale checkpoint request"), "{why}");
        }
        travel(&mut game, command);
    }
    assert!(fs::metadata(dir.join("heads")).unwrap().len() <= CAP);
    game
}

#[test]
#[ignore = "kills 56 full-size native writers"]
fn interrupt_each_phase_cancel_from_both_sides_of_readiness_and_retry() {
    for fault in ["partial", "synced", "published", "durable"] {
        let scratch = scratch();
        let root = scratch.path();
        let dir = root.join("family");
        Probe::Departure.prepare(&dir, "test", NORMAL - 160);
        let history = |s: &Player| Sha256::digest(serde_json::to_vec(s.branches()).unwrap());
        let trips = |s: &Player| {
            serde_json::to_value(s.custody()).unwrap()["trips"]
                .as_array()
                .unwrap()
                .to_vec()
        };
        let (expected, prior) = {
            let game = open(&dir);
            (history(&game), trips(&game))
        };
        for (action, phase, holder) in [
            ("depart", Phase::Transit, None),
            ("cancel", Phase::Activated, Some(CHILD)),
            ("ack", Phase::Controlled, Some(CHILD)),
            ("depart", Phase::Transit, None),
            ("ready", Phase::Ready, None),
            ("cancel", Phase::Activated, Some(CHILD)),
            ("ack", Phase::Controlled, Some(CHILD)),
            ("depart", Phase::Transit, None),
            ("ready", Phase::Ready, None),
            ("ready", Phase::Ready, None),
            ("activate", Phase::Activated, Some(ROOT)),
            ("ack", Phase::Controlled, Some(ROOT)),
            ("ack", Phase::Controlled, Some(ROOT)),
            ("spend", Phase::Controlled, Some(ROOT)),
        ] {
            let game = retry(root, action, fault);
            assert_eq!(game.custody().phase(), phase);
            assert_eq!(game.custody().holder(), holder);
            assert_eq!(game.custody().spent(), action == "spend");
            assert_eq!(game.spendable(), game.controlled() && action != "spend");
            assert_eq!(history(&game), expected);
            assert!(trips(&game).starts_with(&prior));
        }
        let mut game = open(&dir);
        let current = trips(&game);
        let cancelled: Vec<_> = current[prior.len()..]
            .iter()
            .map(|trip| trip["landing"]["cancelled"].as_bool().unwrap())
            .collect();
        assert_eq!(cancelled, [true, true, false]);
        let spent = game.custody().spent_at().unwrap();
        assert_eq!(spent.point.branch, ROOT);
        travel(&mut game, Acknowledge);
        assert!(game.controlled() && !game.spendable());
        for illegal in [Cancel, Spend] {
            assert!(
                game.commit(&game.ticket(), Change::Travel(illegal))
                    .is_err()
            );
        }
        assert_eq!(game.custody().spent_at(), Some(spent));
        assert_eq!(history(&game), expected);
        assert_eq!(trips(&game), current);
        println!(
            "{fault} recovered 14 interrupted writes, 2 cancels, 1 spend, {} bytes",
            heads(&dir).len()
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "writes a full 8 MiB family and lowers the child process file size limit"]
fn disk_write_failure_leaves_the_transit_retryable() {
    let scratch = scratch();
    let root = scratch.path();
    let dir = root.join("family");
    Probe::Departure.prepare(&dir, "test", NORMAL - 16);
    {
        let mut game = open(&dir);
        travel(&mut game, Acknowledge);
        let request = depart(&game.book);
        travel(&mut game, request);
    }
    let before = heads(&dir);
    let ticket = interrupt(root, "ready", "fsize");
    assert!(heads(&dir) == before);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    for _ in 0..2 {
        let game = open(&dir);
        assert_eq!(game.ticket(), ticket);
        assert_eq!(game.custody().phase(), Phase::Transit);
        assert_eq!(game.custody().holder(), None);
    }
    let mut game = open(&dir);
    assert_eq!(
        game.commit(&ticket, Change::Travel(Ready)),
        Ok(Outcome::Applied)
    );
    for cmd in [Cancel, Acknowledge, Spend] {
        travel(&mut game, cmd);
    }
    assert_eq!(game.custody().holder(), Some(CHILD));
    assert!(game.controlled() && !game.spendable());
    assert!(game.commit(&game.ticket(), Change::Travel(Spend)).is_err());
    println!(
        "EFBIG at Ready left {} bytes unchanged, retried, cancelled, spent once",
        before.len()
    );
}
