//! Three processes. Only the authority has access to both input streams.
use super::*;
use std::{fs, process::Stdio};

const CHILD: &str = "BLOCKLOOM_TEST_ARENA_SEAT";
const DEADLINE: Duration = Duration::from_secs(24);

#[derive(Serialize, Deserialize)]
struct Trace {
    cuts: Vec<sim::Checkpoint>,
    cues: Vec<Effect>,
    predicted: bool,
}

// Read the public board, park a runner on each side in turn, then alternate pickups.
fn steer(s: State, seat: usize) -> Input {
    let [left, right] = s.position;
    let here = s.position[seat];
    let inner = Cell { x: 8, y: 3 };
    let goal = match seat {
        0 if left.x <= 5 && right != inner => Cell { x: 3, y: 5 },
        1 if left.x <= 5 => inner,
        _ if s.collector.is_some_and(|n| n as usize != seat) => here,
        _ if here == s.star => Cell { x: 8, y: 4 },
        _ => s.star,
    };
    let dx = (goal.x as i8 - here.x as i8).signum();
    let dy = if dx == 0 {
        (goal.y as i8 - here.y as i8).signum()
    } else {
        0
    };
    Input {
        dx,
        dy,
        dash: false,
    }
}

fn play(root: &Path, seat: usize) {
    let (rules, manifest) = load(&root.join("arena")).unwrap();
    let invite = read_code(&root.join(format!("{seat}.invite"))).unwrap();
    let link = Guest::connect(
        &invite,
        manifest,
        ClientOptions {
            impairment: Impairment::one_way(50, 0.02, 333 + seat as u64),
            ..default()
        },
    )
    .unwrap();
    let mut game = MatchView::new(&rules).unwrap();
    let mut player = client::Player::new(link, rules, manifest);
    let mut trace = Trace {
        cuts: Vec::new(),
        cues: Vec::new(),
        predicted: false,
    };
    let mut issued = 0;
    let start = Instant::now();
    loop {
        assert!(
            start.elapsed() < DEADLINE,
            "seat {seat} stuck at {:?}",
            game.confirmed
        );
        let high = player.cut().map_or(0, |cp| cp.high[seat]);
        let sequence = high + player.diagnostics().0 as u64;
        let moving = game.seat == Some(seat) && high >= issued;
        game.input = if moving {
            steer(game.confirmed, seat)
        } else {
            Input::default()
        };
        game.effects.clear();
        player.poll(&mut game).unwrap();
        if let Some(cut) = player.cut() {
            if moving {
                let new = cut.high[seat] + player.diagnostics().0 as u64;
                if new > sequence {
                    issued = new;
                }
            }
            trace.predicted |= game.local.is_some_and(|p| p != cut.state.position[seat]);
            trace.cues.extend_from_slice(&game.effects);
            if trace.cuts.last() != Some(&cut) {
                assert_eq!(cut.event_cursor, trace.cues.len() as u64);
                trace.cuts.push(cut);
            }
            if cut.state.intermission > 0 {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    fs::write(
        root.join(format!("{seat}.json")),
        serde_json::to_vec(&trace).unwrap(),
    )
    .unwrap();
}

fn run_match(profile: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = root.join("arena");
    create(&project, &[profile.into(), "cooperative".into()]).unwrap();
    let (rules, manifest) = load(&project).unwrap();
    let link = Host::open(
        "127.0.0.1:0".parse().unwrap(),
        manifest,
        ServerOptions {
            impairment: Impairment::one_way(50, 0.02, 777),
            ..default()
        },
    )
    .unwrap();
    let folder = root.join("session");
    let mut room = host::Room::open(&folder, link, rules.arena.clone(), manifest).unwrap();
    let mut children = [0, 1].map(|i| {
        fs::write(root.join(format!("{i}.invite")), room.invite(i)).unwrap();
        blockloom_core::process::background_command(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--nocapture",
                "--test-threads=1",
                "cohort::tests::processes::independent_players",
            ])
            .env(CHILD, i.to_string())
            .current_dir(root)
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    });
    let mut replay = room.cut();
    let mut cuts = vec![replay];
    let mut cues = Vec::new();
    let start = Instant::now();
    loop {
        room.poll().unwrap();
        if room.tick() != replay.state.tick {
            let row = room.latest();
            replay = replay.replay(&rules.arena, row).unwrap();
            assert_eq!(room.cut(), replay);
            cuts.push(replay);
            cues.extend_from_slice(&row.effects);
        }
        if children.iter_mut().all(|p| p.try_wait().unwrap().is_some()) {
            break;
        }
        if start.elapsed() > DEADLINE + Duration::from_secs(5) {
            for child in &mut children {
                let _ = child.kill();
                let _ = child.wait();
            }
            panic!("process timeout at tick {}", room.tick());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    for (seat, child) in children.iter_mut().enumerate() {
        assert!(child.wait().unwrap().success(), "seat {seat} failed");
        let bytes = fs::read(root.join(format!("{seat}.json"))).unwrap();
        let trace: Trace = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(trace.predicted, rules.profile == Profile::Rollback);
        assert_eq!(trace.cues, cues);
        for cp in &trace.cuts {
            assert_eq!(cp, &cuts[cp.state.tick as usize]);
        }
        assert!(trace.cuts.last().unwrap().state.intermission > 0);
        eprintln!(
            "{profile} host ticks={} seat={seat} verified cuts={} ordered effects={}",
            room.tick(),
            trace.cuts.len(),
            trace.cues.len()
        );
    }
    let collectors: Vec<_> = cues
        .iter()
        .filter_map(|e| match *e {
            Effect::Collect { seat, .. } => Some(seat),
            _ => None,
        })
        .collect();
    assert_eq!(collectors, [1, 0, 1, 0, 1]);
    assert_eq!(cues.last(), Some(&Effect::Win { seat: 1 }));
    assert_eq!(cues.len(), 6);
    drop(room);
    assert_eq!(
        store::verify(&folder, rules.arena, manifest).unwrap(),
        replay
    );
}

#[test]
#[ignore = "runs two live matches with independent native player processes"]
fn independent_players() {
    if let Ok(seat) = std::env::var(CHILD) {
        play(&std::env::current_dir().unwrap(), seat.parse().unwrap());
        return;
    }
    for profile in ["confirmed", "rollback"] {
        run_match(profile);
    }
}
