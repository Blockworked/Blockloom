//! Shared by the probe and session tests: the golden project and a
//! made-up editing session.
#![allow(dead_code)]

use blockloom_collab::unique_ids;
use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
use blockloom_core::project::{Project, read_project_dir};
use blockloom_core::value::Value;
use std::path::Path;
use std::sync::Arc;

pub fn kitchen() -> Project {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../blockloom-core/tests/fixtures/golden/kitchen-2d/input");
    let mut p = read_project_dir(&dir).expect("golden project");
    unique_ids(&mut p);
    p
}

/// xorshift, so the session is the same every run without a new dependency.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

pub fn mov(id: String, steps: f64) -> Instruction {
    Instruction {
        id,
        kind: InstructionKind::Move {
            steps: Value::number(steps),
        },
    }
}

/// One edit of the kind a person makes in the editor: change a number,
/// add a block, drag one between stacks, delete one, or move an actor.
pub fn edit(p: &mut Project, rng: &mut Rng, n: usize) {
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
                for top in &mut Arc::make_mut(s).instructions {
                    top.walk_mut(&mut |i| {
                        if matches!(i.kind, InstructionKind::Move { .. }) {
                            moves.push(i as *mut Instruction);
                        }
                    });
                }
            }
            if moves.is_empty() {
                g.strands.push(Arc::new(Strand {
                    id: format!("s{n}"),
                    x: 0,
                    y: 0,
                    instructions: vec![mov(format!("b{n}"), 1.0)].into(),
                }));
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
                g.strands.push(Arc::new(Strand {
                    id: format!("s{n}"),
                    x,
                    y: 0,
                    instructions: Default::default(),
                }));
            }
            let at = rng.below(g.strands.len());
            Arc::make_mut(&mut g.strands[at])
                .instructions
                .push(mov(format!("b{n}"), 1.0));
        }
        55..70 => {
            let from: Vec<usize> = (0..g.strands.len())
                .filter(|&i| movable(&g.strands[i]) > 0)
                .collect();
            if !from.is_empty() && g.strands.len() >= 2 {
                let a = from[rng.below(from.len())];
                let choices: Vec<usize> = g.strands[a]
                    .instructions
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| !i.is_header())
                    .map(|(k, _)| k)
                    .collect();
                let block = Arc::make_mut(&mut g.strands[a])
                    .instructions
                    .remove(choices[rng.below(choices.len())]);
                let mut b = rng.below(g.strands.len());
                if b == a {
                    b = (b + 1) % g.strands.len();
                }
                Arc::make_mut(&mut g.strands[b]).instructions.push(block);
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
                Arc::make_mut(&mut g.strands[a])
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
