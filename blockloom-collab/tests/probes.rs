//! Study 088's size and load probes. Timings need a release build:
//! `cargo test --release -p blockloom-collab --test probes -- --ignored --nocapture`

mod common;

use blockloom_collab::Replica;
use blockloom_core::blocks::Strand;
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Visual;
use common::{Rng, edit, kitchen, mov};
use std::time::Instant;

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
    let (mut import, mut read) = (f64::MAX, f64::MAX);
    for _ in 0..runs {
        let t = Instant::now();
        let parsed: Project = serde_json::from_str(&json).unwrap();
        plain = plain.min(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        let replica = Replica::from_snapshot(&snapshot, 2).unwrap();
        let imported = t.elapsed().as_secs_f64() * 1000.0;
        let (back, _) = replica.project(&parsed);
        let total = t.elapsed().as_secs_f64() * 1000.0;
        loro = loro.min(total);
        import = import.min(imported);
        read = read.min(total - imported);
        assert_eq!(back.scenes.len(), p.scenes.len());
    }
    println!(
        "{label}: JSON {} parses in {plain:.2} ms; Loro snapshot {} loads and reads in {loro:.2} ms (+{:.2} ms; import {import:.2}, read {read:.2})",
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
            actor.graph.strands.push(std::sync::Arc::new(Strand {
                id: format!("a{a}s{s}"),
                x: s * 200,
                y: 0,
                instructions,
            }));
        }
        big.active_scene_mut().actors.push(actor);
    }
    load(&big, "kitchen-2d + 300 actors, 24,000 blocks");
    // Sharing: write the document, then export the snapshot a guest gets.
    let t = Instant::now();
    let mut session = blockloom_collab::Session::host(&big, 1);
    let hosted = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let snapshot = session.snapshot();
    println!(
        "24,000 blocks: shared in {hosted:.2} ms, snapshot of {} exported in {:.2} ms",
        kib(snapshot.len()),
        t.elapsed().as_secs_f64() * 1000.0
    );
    // One block added to one actor, recorded through the editor's diff.
    let mut edited = big.clone();
    let mut best = f64::MAX;
    for n in 0..5 {
        let actor = edited.active_scene_mut().actors.last_mut().unwrap();
        std::sync::Arc::make_mut(&mut actor.graph.strands[0])
            .instructions
            .push(mov(format!("probe{n}"), 1.0));
        let t = Instant::now();
        session.local_edit(&edited);
        best = best.min(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!("24,000 blocks: one edit recorded in {best:.2} ms");
    assert!(extra <= 50.0, "loading adds {extra:.2} ms");
}
