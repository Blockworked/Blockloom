//! Emit a public simulation trace for scripts/compare-cohorts.py.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn main() {
    eprintln!("Unsupported cohort target: run the comparison on Linux x64");
    std::process::exit(1);
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn main() {
    use blockloom_core::{
        multiplayer::{cohort::*, source_digest},
        project::Project,
        scene::Mode,
    };
    use std::io::Write;

    let args: Vec<_> = std::env::args().skip(1).collect();
    let [dir, map, mode, repeat] = args.as_slice() else {
        panic!("Missing fixture arguments: use scripts/compare-cohorts.py");
    };
    let root = std::path::Path::new(dir);
    let repeat = repeat.parse::<usize>().unwrap();
    let rules = Rules {
        arena: match map.as_str() {
            "relay" => Arena::relay(),
            "race" => Arena::default(),
            // The first wet edge coincides with seat 1 entering a barrier.
            "sluice" => Arena {
                sluice_ticks: 14,
                ..Arena::relay()
            },
            _ => panic!("Unknown map: use race, relay or sluice"),
        },
        profile: match mode.as_str() {
            "confirmed" => Profile::Confirmed,
            "rollback" => Profile::Rollback,
            _ => panic!("Unknown profile: use confirmed or rollback"),
        },
    };
    let mut project = Project::starter("Trace", Mode::TwoD);
    project.actors.clear();
    project.id = "fixture".into();
    project.scenes[0].id = "board".into();
    project.active_scene = "board".into();
    project.default_scene = "board".into();
    project.multiplayer.enabled = true;
    project.multiplayer.cohort = Some(rules.clone());
    std::fs::create_dir(root).unwrap();
    let manifest = rules
        .manifest(
            &project,
            store::executable().unwrap(),
            &source_digest(root).unwrap(),
        )
        .unwrap();
    std::fs::write(
        root.join("arena.json"),
        serde_json::to_vec(&rules.arena).unwrap(),
    )
    .unwrap();
    let mut tape = std::io::BufWriter::new(std::fs::File::create(root.join("match.tape")).unwrap());
    let mut bytes = std::io::BufWriter::new(std::fs::File::create(root.join("canonical")).unwrap());
    let base = Checkpoint::new(&rules.arena, manifest, [46; 16]).unwrap();
    writeln!(
        tape,
        "{}",
        serde_json::json!({"base":base, "anchor":base.anchor()})
    )
    .unwrap();
    let mut host =
        Authority::restore(rules.arena.clone(), manifest, base, base.anchor(), []).unwrap();
    let mut clients =
        [0, 1].map(|i| Replica::install(rules.clone(), manifest, host.baseline(i)).unwrap());
    let mut batches = [Vec::new(), Vec::new()];
    for t in 1..=600usize {
        if t == 201 || t == 401 {
            let (base, tail) = host.history();
            let old = host.sealed();
            host = Authority::restore(
                rules.arena.clone(),
                manifest,
                base,
                base.anchor(),
                tail.iter().cloned(),
            )
            .unwrap();
            assert_eq!(old, host.sealed());
            for (i, client) in clients.iter_mut().enumerate() {
                client.rebase(host.baseline(i as u8)).unwrap();
            }
        }
        let first = (repeat.wrapping_mul(37) ^ (t >> (repeat % 7))) & 1;
        for i in [first, 1 - first] {
            let mut input = Input::default();
            let phase = (t - 1) % 300 + 1;
            let dir = if rules.arena.sluice_ticks != 0 && t >= 350 {
                // Dash through the opening on the wet tick. Restore at 400 while full.
                match (i, t) {
                    (0, 351..=358) => (1, 0),
                    (1, 351..=365) | (0, 410) => (-1, 0),
                    (1, 372) => {
                        input.dash = true;
                        (-1, 0)
                    }
                    _ => (0, 0),
                }
            } else if rules.arena.cooperative {
                match (i, phase) {
                    (0, 1..=8 | 58..=86) => (1, 0),
                    (1, 1..=43) => (-1, 0),
                    (1, 44..=57) => (0, -1),
                    (0, 9..=57) | (1, 58..=110) => (0, 0),
                    _ => {
                        let s = host.sealed().state;
                        let to = s.star;
                        let at = s.position[i];
                        if s.collector.is_some_and(|seat| seat as usize != i) {
                            (0, 0)
                        } else if at.x != to.x {
                            ((to.x as i8 - at.x as i8).signum(), 0)
                        } else {
                            (0, (to.y as i8 - at.y as i8).signum())
                        }
                    }
                }
            } else {
                let side = if i == 0 { 1 } else { -1 };
                match phase {
                    1..=15 | 37..=50 => (side, 0),
                    16..=36 => (0, -side),
                    51..=100 => (0, 0),
                    _ => {
                        input.dash = (t + i).is_multiple_of(103);
                        [(side, 0), (0, -side), (-side, 0), (0, side)][(t / 22 + i) % 4]
                    }
                }
            };
            (input.dx, input.dy) = dir;
            let cmd = clients[i].propose(input).unwrap();
            if t.is_multiple_of([37, 53][i]) {
                continue;
            }
            assert_eq!(host.submit(i, cmd), Admission::Pending);
            if (t + repeat + i).is_multiple_of(5) {
                assert_eq!(host.submit(i, cmd), Admission::Pending);
            }
        }
        let row = host.seal(|_| Ok(())).unwrap().clone();
        let cp = host.sealed();
        writeln!(tape, "{}", serde_json::to_string(&row).unwrap()).unwrap();
        for field in [
            row.input_bytes(),
            cp.state.canonical(),
            row.effect_bytes(),
            cp.state_hash.to_vec(),
            cp.prefix.to_vec(),
        ] {
            bytes
                .write_all(&(field.len() as u32).to_le_bytes())
                .unwrap();
            bytes.write_all(&field).unwrap();
        }
        for (i, (client, batch)) in clients.iter_mut().zip(&mut batches).enumerate() {
            batch.push(row.clone());
            if t.is_multiple_of([4, 10][i]) {
                let cues = client.receive(batch).unwrap();
                assert!(cues.iter().eq(batch.iter().flat_map(|r| &r.effects)));
                assert_eq!(client.confirmed(), cp);
                if repeat % 2 == 1 {
                    // Enable extra verification and duplicate delivery on alternate runs.
                    cp.validate(&rules.arena, manifest, cp.anchor()).unwrap();
                    assert!(client.receive(batch).unwrap().is_empty());
                }
                batch.clear();
            }
        }
    }
    tape.flush().unwrap();
    bytes.flush().unwrap();
}
