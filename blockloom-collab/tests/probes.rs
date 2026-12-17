//! Study 088's size and load probes. Timings need a release build:
//! `cargo test --release -p blockloom-collab --test probes -- --ignored --nocapture`

use blockloom_collab::{Replica, unique_ids};
use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
use blockloom_core::project::{Actor, Project, read_project_dir};
use blockloom_core::scene::Visual;
use blockloom_core::value::Value;
use std::path::Path;
use std::time::Instant;

fn kitchen() -> Project {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../blockloom-core/tests/fixtures/golden/kitchen-2d/input");
    let mut p = read_project_dir(&dir).expect("golden project");
    unique_ids(&mut p);
    p
}

/// xorshift, so the session is the same every run without a new dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mov(id: String, steps: f64) -> Instruction {
    Instruction {
        id,
        kind: InstructionKind::Move {
            steps: Value::number(steps),
        },
    }
}

/// One edit of the kind a person makes in the editor: change a number,
/// add a block, drag one between stacks, delete one, or move an actor.
fn edit(p: &mut Project, rng: &mut Rng, n: usize) {
    let scene = p.scenes.iter_mut().max_by_key(|s| s.actors.len()).unwrap();
    let count = scene.actors.len();
    let actor = &mut scene.actors[rng.below(count)];
    let g = &mut actor.graph;
    let roll = rng.below(100);
    let movable = |s: &Strand| {
        s.instructions
            .iter()
            .enumerate()
            .filter(|(_, i)| !i.is_header())
            .count()
    };
    match roll {
        0..35 => {
            let mut moves = Vec::new();
            for s in &mut g.strands {
                for top in &mut s.instructions {
                    top.walk_mut(&mut |i| {
                        if matches!(i.kind, InstructionKind::Move { .. }) {
                            moves.push(i as *mut Instruction);
                        }
                    });
                }
            }
            if moves.is_empty() {
                g.strands.push(Strand {
                    id: format!("s{n}"),
                    x: 0,
                    y: 0,
                    instructions: vec![mov(format!("b{n}"), 1.0)],
                });
            } else {
                let pick = moves[rng.below(moves.len())];
                // Safe: the pointers came from this graph and nothing else touches it here.
                unsafe {
                    (*pick).kind = InstructionKind::Move {
                        steps: Value::number(rng.below(100) as f64),
                    }
                };
            }
        }
        35..55 => {
            if g.strands.is_empty() || rng.below(4) == 0 {
                let x = rng.below(2000) as i32;
                g.strands.push(Strand {
                    id: format!("s{n}"),
                    x,
                    y: 0,
                    instructions: Vec::new(),
                });
            }
            let at = rng.below(g.strands.len());
            g.strands[at].instructions.push(mov(format!("b{n}"), 1.0));
        }
        55..70 => {
            let from: Vec<usize> = (0..g.strands.len())
                .filter(|&i| movable(&g.strands[i]) > 0)
                .collect();
            if from.len() >= 1 && g.strands.len() >= 2 {
                let a = from[rng.below(from.len())];
                let choices: Vec<usize> = g.strands[a]
                    .instructions
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| !i.is_header())
                    .map(|(k, _)| k)
                    .collect();
                let block = g.strands[a]
                    .instructions
                    .remove(choices[rng.below(choices.len())]);
                let mut b = rng.below(g.strands.len());
                if b == a {
                    b = (b + 1) % g.strands.len();
                }
                g.strands[b].instructions.push(block);
            }
        }
        70..80 => {
            let from: Vec<usize> = (0..g.strands.len())
                .filter(|&i| movable(&g.strands[i]) > 0)
                .collect();
            if !from.is_empty() {
                let a = from[rng.below(from.len())];
                let choices: Vec<usize> = g.strands[a]
                    .instructions
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| !i.is_header())
                    .map(|(k, _)| k)
                    .collect();
                g.strands[a]
                    .instructions
                    .remove(choices[rng.below(choices.len())]);
            }
        }
        _ => {
            actor.components.placement_mut().position[0] = rng.below(1000) as f32;
        }
    }
    g.strands.retain(|s| !s.instructions.is_empty());
}

fn kib(n: usize) -> String {
    format!("{:.1} KiB", n as f64 / 1024.0)
}

/// A 30-minute session at one edit every second: the history must stay
/// under 10x the project's JSON.
#[test]
#[ignore]
fn history_after_a_session() {
    let mut p = kitchen();
    let replica = Replica::new(&p, 1);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let start = Instant::now();
    let edits = 1800;
    for n in 0..edits {
        edit(&mut p, &mut rng, n);
        replica.commit(&p);
    }
    let per_edit = start.elapsed() / edits as u32;
    let json = serde_json::to_vec(&p).unwrap().len();
    let snapshot = replica.snapshot().len();
    let ratio = snapshot as f64 / json as f64;
    println!(
        "{edits} edits: project JSON {}, Loro snapshot with history {}, {ratio:.2}x; {per_edit:?} per commit",
        kib(json),
        kib(snapshot)
    );
    let (back, report) = replica.project(&p);
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(
        serde_json::to_string(&back).unwrap(),
        serde_json::to_string(&p).unwrap()
    );
    assert!(ratio <= 10.0, "history is {ratio:.2}x the JSON");
}

fn load(p: &Project, label: &str) -> f64 {
    let json = serde_json::to_string(p).unwrap();
    let snapshot = Replica::new(p, 1).snapshot();
    let runs = 5;
    let mut plain = f64::MAX;
    let mut loro = f64::MAX;
    for _ in 0..runs {
        let t = Instant::now();
        let parsed: Project = serde_json::from_str(&json).unwrap();
        plain = plain.min(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        let replica = Replica::from_snapshot(&snapshot, 2).unwrap();
        let (back, _) = replica.project(&parsed);
        loro = loro.min(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(back.scenes.len(), p.scenes.len());
    }
    println!(
        "{label}: JSON {} parses in {plain:.2} ms; Loro snapshot {} loads and reads in {loro:.2} ms (+{:.2} ms)",
        kib(json.len()),
        kib(snapshot.len()),
        loro - plain
    );
    loro - plain
}

/// The largest project in the repo, and a made-up big one for scale.
#[test]
#[ignore]
fn snapshot_load_time() {
    let extra = load(&kitchen(), "kitchen-2d");
    let mut big = kitchen();
    let visual = Visual::Rect {
        color: "#FFFFFF".into(),
        size: [10.0, 10.0],
    };
    for a in 0..300 {
        let mut actor = Actor::new(format!("Actor {a}"), visual.clone());
        actor.id = format!("a{a}");
        for s in 0..10 {
            let instructions = (0..8)
                .map(|b| mov(format!("a{a}s{s}b{b}"), b as f64))
                .collect();
            actor.graph.strands.push(Strand {
                id: format!("a{a}s{s}"),
                x: s * 200,
                y: 0,
                instructions,
            });
        }
        big.active_scene_mut().actors.push(actor);
    }
    load(&big, "kitchen-2d + 300 actors, 24,000 blocks");
    assert!(extra <= 50.0, "loading adds {extra:.2} ms");
}
